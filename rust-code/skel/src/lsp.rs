use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::check::{self, BUILTINS, Diag, Ty};
use crate::index::{self, Def, Index, Sym};
use crate::lex::{self, KEYWORDS, Span, Tok};
use crate::{Repos, Source, all_references, canonical, load, locate, references};

pub fn run(repos: Option<Repos>) -> bool {
    let mut server = Server {
        repos,
        docs: HashMap::new(),
    };
    let mut input = io::stdin().lock();
    while let Some(message) = receive(&mut input) {
        let method = message["method"].as_str().unwrap_or("");
        let params = &message["params"];
        let document = &params["textDocument"];
        let uri = document["uri"].as_str().unwrap_or("");
        let result = match method {
            "exit" => return true,
            "initialize" => Ok(capabilities()),
            "shutdown" => Ok(Value::Null),
            "textDocument/didOpen" => Ok(server.edit(uri, document["text"].as_str())),
            "textDocument/didChange" => {
                let changes = params["contentChanges"].as_array();
                let last = changes.and_then(|changes| changes.last());
                Ok(server.edit(uri, last.and_then(|change| change["text"].as_str())))
            }
            "textDocument/didClose" => Ok(server.edit(uri, None)),
            "textDocument/hover" => Ok(server.hover(params)),
            "textDocument/definition" => Ok(server.definition(params)),
            "textDocument/references" => Ok(server.references(params)),
            "textDocument/rename" => server.rename(params),
            "textDocument/documentSymbol" => Ok(server.symbols(params)),
            "textDocument/completion" => Ok(server.completion(params)),
            _ => Err((-32601, format!("{method} is not supported"))),
        };
        let Some(id) = message.get("id").filter(|_| !method.is_empty()) else {
            continue;
        };
        send(&match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        });
    }
    false
}

struct Server<'a> {
    repos: Option<Repos<'a>>,
    docs: HashMap<PathBuf, Doc>,
}

struct Doc {
    uri: String,
    path: PathBuf,
    text: String,
    state: Option<State>,
}

struct State {
    sources: Vec<Source>,
    index: Index,
    links: Vec<Link>,
}

struct Link {
    at: Span,
    file: PathBuf,
    text: String,
}

type Failure = (i64, String);

impl Server<'_> {
    fn edit(&mut self, uri: &str, text: Option<&str>) -> Value {
        let path = path_of(uri);
        let key = canonical(&path);
        let state = self.docs.remove(&key).and_then(|doc| doc.state);
        match text {
            Some(text) => {
                let doc = Doc {
                    uri: uri.to_string(),
                    path,
                    text: text.to_string(),
                    state,
                };
                self.docs.insert(key, doc);
            }
            None => publish(uri, Vec::new()),
        }
        let keys: Vec<PathBuf> = self.docs.keys().cloned().collect();
        for key in keys {
            let doc = &self.docs[&key];
            let (diagnostics, state) = self.analyse(&doc.path, &doc.text);
            publish(&doc.uri, diagnostics);
            if let (Some(state), Some(doc)) = (state, self.docs.get_mut(&key)) {
                doc.state = Some(state);
            }
        }
        Value::Null
    }

    fn hover(&self, params: &Value) -> Value {
        let Some((_, state, at, def)) = self.symbol(params) else {
            return Value::Null;
        };
        let Some((code, about)) = index::describe(&state.index, &state.sources, def) else {
            return Value::Null;
        };
        json!({
            "contents": {"kind": "markdown", "value": format!("```skel\n{code}\n```\n{about}")},
            "range": range(&state.sources[0].text, at),
        })
    }

    fn definition(&self, params: &Value) -> Value {
        let Some((_, state, offset)) = self.cursor(params) else {
            return Value::Null;
        };
        let symbols = mentions(state, offset).map(|(_, def)| self.location(state, def));
        let links = state
            .links
            .iter()
            .filter(|link| covers(link.at, offset))
            .filter_map(|link| {
                let text = self.read(&link.file).ok()?;
                let hi = |lo| lo + link.text.len();
                let span = text.find(&link.text).map(|lo| Span {
                    file: 0,
                    lo,
                    hi: hi(lo),
                });
                let range = range(&text, span.unwrap_or_default());
                Some(json!({"uri": self.uri(&link.file), "range": range}))
            });
        symbols.chain(links).collect()
    }

    fn references(&self, params: &Value) -> Value {
        let declaration = params["context"]["includeDeclaration"].as_bool() != Some(false);
        let Some((doc, state, _, def)) = self.symbol(params) else {
            return Value::Null;
        };
        self.occurrences(doc, state, def)
            .into_values()
            .filter(|(_, defines, _)| declaration || !defines)
            .map(|(location, _, _)| location)
            .collect()
    }

    fn rename(&self, params: &Value) -> Result<Value, Failure> {
        let Some((doc, state, _, def)) = self.symbol(params) else {
            return Ok(Value::Null);
        };
        let new = params["newName"].as_str().unwrap_or("");
        let Some(found) = state.index.defs.get(&def) else {
            return Ok(Value::Null);
        };
        let old = found.name.as_str();
        match (capital(old), capital(new)) {
            (Some(old), Some(new)) if old == new => {}
            (Some(true), _) => {
                return Err((
                    -32602,
                    format!("`{new}` is not a name that starts with a capital"),
                ));
            }
            _ => return Err((-32602, format!("`{new}` is not a lower-case name"))),
        }
        let mut changes = Map::new();
        for (location, _, shorthand) in self.occurrences(doc, state, def).into_values() {
            let uri = location["uri"].as_str().unwrap_or("").to_string();
            let text = match (shorthand, found.sym) {
                (false, _) => new.to_string(),
                (true, Sym::Field) => format!("{new}: {old}"),
                (true, _) => format!("{old}: {new}"),
            };
            let edit = json!({"range": location["range"], "newText": text});
            match changes.entry(uri).or_insert_with(|| json!([])) {
                Value::Array(edits) => edits.push(edit),
                _ => {}
            }
        }
        Ok(json!({"changes": changes}))
    }

    fn symbols(&self, params: &Value) -> Value {
        let Some((_, state)) = self.current(params) else {
            return Value::Null;
        };
        let text = &state.sources[0].text;
        let mut defs: Vec<(&Span, &Def)> = state
            .index
            .defs
            .iter()
            .filter(|(span, def)| span.file == 0 && def.sym != Sym::Local)
            .collect();
        defs.sort_by_key(|(span, _)| span.lo);
        let symbol = |span: &Span, def: &Def, children: Vec<Value>| {
            json!({
                "name": def.name,
                "kind": kinds(def.sym).0,
                "range": range(text, *span),
                "selectionRange": range(text, *span),
                "children": children,
            })
        };
        let top = defs.iter().filter(|(_, def)| def.owner.is_empty());
        top.map(|(span, def)| {
            let inside = |child: &Def| {
                child.owner == def.name
                    && matches!(
                        (def.sym, child.sym),
                        (Sym::Component, Sym::Fn) | (Sym::Type, Sym::Variant | Sym::Field)
                    )
            };
            let children = defs.iter().filter(|(_, child)| inside(child));
            let children = children.map(|(span, child)| symbol(span, child, Vec::new()));
            symbol(span, def, children.collect())
        })
        .collect()
    }

    fn completion(&self, params: &Value) -> Value {
        let doc = self.docs.get(&canonical(&path_of(uri_in(params))));
        let Some((doc, state)) = doc.and_then(|doc| Some((doc, doc.state.as_ref()?))) else {
            return Value::Null;
        };
        let offset = offset(&doc.text, &params["position"]);
        let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let before = doc.text[..offset].trim_end_matches(part);
        let chain = &before[before.trim_end_matches(|c| part(c) || c == '.').len()..];
        let here = |span: &Span| span.file == 0 && span.lo <= offset;
        let defs = &state.index.defs;
        let latest = |sym: Sym, name: Option<&str>| {
            defs.iter()
                .filter(|(span, def)| here(span) && def.sym == sym)
                .filter(|(_, def)| name.is_none_or(|name| def.name == name))
                .max_by_key(|(span, _)| span.lo)
        };
        let named = |span: &Span| match state.index.types.get(span) {
            Some(Ty::Named(name)) => name.as_str(),
            _ => "",
        };
        let mut items = BTreeMap::new();
        let mut add = |label: &str, kind: u8, detail: String| {
            items.insert(
                label.to_string(),
                json!({"label": label, "kind": kind, "detail": detail}),
            );
        };
        let wanted: Box<dyn Fn(&Span, &Def) -> bool> = match chain.strip_suffix('.') {
            Some(path) => {
                let mut fields = path.split('.');
                let root = latest(Sym::Local, fields.next());
                let mut owner = root.map_or("", |(span, _)| named(span));
                for field in fields {
                    let found = defs.iter().find(|(_, def)| {
                        def.sym == Sym::Field && def.owner == owner && def.name == field
                    });
                    owner = found.map_or("", |(span, _)| named(span));
                }
                Box::new(move |_, def| match def.sym {
                    Sym::Fn => !path.is_empty() && def.owner == path,
                    Sym::Field => !owner.is_empty() && def.owner == owner,
                    _ => false,
                })
            }
            None => {
                KEYWORDS
                    .iter()
                    .for_each(|word| add(word, 14, String::new()));
                let builtins = BUILTINS.iter().chain(&["Some", "None"]);
                builtins.for_each(|name| add(name, 22, String::new()));
                let (start, owner) = latest(Sym::Fn, None)
                    .map_or((0, ""), |(span, def)| (span.lo, def.owner.as_str()));
                Box::new(move |span, def| match def.sym {
                    Sym::Local => here(span) && start < span.lo,
                    Sym::Fn => def.owner.is_empty() || def.owner == owner,
                    Sym::Field => false,
                    _ => true,
                })
            }
        };
        for (span, def) in defs.iter().filter(|(span, def)| wanted(span, def)) {
            let detail = match state.index.types.get(span) {
                Some(ty) => ty.to_string(),
                None => def.owner.clone(),
            };
            add(&def.name, kinds(def.sym).1, detail);
        }
        items.into_values().collect()
    }

    fn analyse(&self, path: &Path, text: &str) -> (Vec<Value>, Option<State>) {
        let (sources, file) = load(path, text.to_string(), &|path| self.read(path));
        let file = match file {
            Ok(file) => file,
            Err((span, message)) => {
                let diag = Diag {
                    span,
                    message,
                    warning: false,
                };
                return (vec![diagnostic(&sources, &diag)], None);
            }
        };
        let checked = check::check(&file);
        let mut diags = checked.diags;
        if let Some(repos) = self.repos {
            diags.extend(references(&file, &sources, repos));
        }
        let diagnostics = diags
            .iter()
            .map(|diag| diagnostic(&sources, diag))
            .collect();
        let beside = |span: &Span, name: &str| {
            let dir = sources[span.file].path.parent();
            dir.unwrap_or(Path::new(".")).join(name)
        };
        let imports = file.imports.iter().map(|(import, span)| Link {
            at: *span,
            file: beside(span, import),
            text: String::new(),
        });
        let implementations = all_references(&file).filter_map(|reference| {
            let spec = &sources[reference.span.file].path;
            let (_, symbol, file) = locate(reference, spec, self.repos.unwrap_or(&[]))?;
            Some(Link {
                at: reference.span,
                file,
                text: symbol.to_string(),
            })
        });
        let links = imports.chain(implementations).collect();
        let index = index::index(&file, &sources, checked.types, checked.binds);
        let state = State {
            sources,
            index,
            links,
        };
        (diagnostics, Some(state))
    }

    fn symbol(&self, params: &Value) -> Option<(&Doc, &State, Span, Span)> {
        let (doc, state, offset) = self.cursor(params)?;
        let (at, def) = mentions(state, offset).next()?;
        Some((doc, state, at, def))
    }

    fn cursor(&self, params: &Value) -> Option<(&Doc, &State, usize)> {
        let (doc, state) = self.current(params)?;
        Some((doc, state, offset(&doc.text, &params["position"])))
    }

    fn current(&self, params: &Value) -> Option<(&Doc, &State)> {
        let doc = self.docs.get(&canonical(&path_of(uri_in(params))))?;
        let state = doc.state.as_ref()?;
        (state.sources[0].text == doc.text).then_some((doc, state))
    }

    fn location(&self, state: &State, span: Span) -> Value {
        let source = &state.sources[span.file];
        json!({"uri": self.uri(&source.path), "range": range(&source.text, span)})
    }

    fn uri(&self, path: &Path) -> String {
        let path = canonical(path);
        match self.docs.get(&path) {
            Some(doc) => doc.uri.clone(),
            None => uri_of(&path),
        }
    }

    fn read(&self, path: &Path) -> io::Result<String> {
        match self.docs.get(&canonical(path)) {
            Some(doc) => Ok(doc.text.clone()),
            None => fs::read_to_string(path),
        }
    }

    fn occurrences(
        &self,
        doc: &Doc,
        state: &State,
        def: Span,
    ) -> BTreeMap<(PathBuf, usize), (Value, bool, bool)> {
        let place = |paths: &[PathBuf], span: Span| (paths[span.file].clone(), span.lo);
        let wanted = place(&paths(state), def);
        let mut roots: Vec<PathBuf> = self.docs.keys().cloned().collect();
        for dir in [doc.path.parent(), wanted.0.parent()].into_iter().flatten() {
            let entries = fs::read_dir(dir).into_iter().flatten().flatten();
            let specs = entries.map(|entry| entry.path()).filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "skel")
            });
            roots.extend(specs.map(|path| canonical(&path)));
        }
        roots.sort();
        roots.dedup();
        let mut found = BTreeMap::new();
        for root in roots {
            let open = self.docs.get(&root).and_then(|doc| {
                let state = doc.state.as_ref()?;
                (state.sources[0].text == doc.text).then_some(state)
            });
            let loaded = match open {
                Some(_) => None,
                None => self
                    .read(&root)
                    .ok()
                    .and_then(|text| self.analyse(&root, &text).1),
            };
            let Some(state) = open.or(loaded.as_ref()) else {
                continue;
            };
            let paths = paths(state);
            let uses = &state.index.uses;
            for (at, target) in uses {
                if place(&paths, *target) == wanted {
                    let shorthand = uses
                        .iter()
                        .any(|other| other.0 == *at && other.1 != *target);
                    let occurrence = (self.location(state, *at), at == target, shorthand);
                    found.insert(place(&paths, *at), occurrence);
                }
            }
        }
        found
    }
}

fn receive(input: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim_end().split_once(':') {
            Some(("Content-Length", value)) => length = value.trim().parse().ok()?,
            Some(_) => {}
            None => break,
        }
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn capabilities() -> Value {
    json!({
        "serverInfo": {"name": "skel"},
        "capabilities": {
            "textDocumentSync": {"openClose": true, "change": 1},
            "hoverProvider": true,
            "definitionProvider": true,
            "referencesProvider": true,
            "renameProvider": true,
            "documentSymbolProvider": true,
            "completionProvider": {"triggerCharacters": ["."]},
        },
    })
}

fn send(message: &Value) {
    let body = message.to_string();
    let mut out = io::stdout().lock();
    let written = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len());
    written.and_then(|_| out.flush()).ok();
}

fn path_of(uri: &str) -> PathBuf {
    let raw = uri.strip_prefix("file://").unwrap_or(uri).as_bytes();
    let mut bytes = Vec::new();
    let mut at = 0;
    while at < raw.len() {
        let hex = raw.get(at + 1..at + 3);
        let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) if raw[at] == b'%' => {
                bytes.push(byte);
                at += 3;
            }
            _ => {
                bytes.push(raw[at]);
                at += 1;
            }
        }
    }
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

fn publish(uri: &str, diagnostics: Vec<Value>) {
    send(&json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {"uri": uri, "diagnostics": diagnostics},
    }));
}

fn range(text: &str, span: Span) -> Value {
    let position = |offset: usize| {
        let before = &text[..offset];
        let line = before.rfind('\n').map_or(0, |nl| nl + 1);
        let character = before[line..].encode_utf16().count();
        json!({"line": before.matches('\n').count(), "character": character})
    };
    json!({"start": position(span.lo), "end": position(span.hi)})
}

fn mentions(state: &State, offset: usize) -> impl Iterator<Item = (Span, Span)> {
    let uses = state.index.uses.iter().copied();
    uses.filter(move |(at, _)| covers(*at, offset))
}

fn covers(span: Span, offset: usize) -> bool {
    span.file == 0 && span.lo <= offset && offset <= span.hi
}

fn capital(name: &str) -> Option<bool> {
    match lex::lex(name, 0).ok()?.as_slice() {
        [first, _] => match first.tok {
            Tok::Upper(_) => Some(true),
            Tok::Lower(_) => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn kinds(sym: Sym) -> (u8, u8) {
    match sym {
        Sym::Type => (23, 22),
        Sym::Variant => (22, 20),
        Sym::Field => (8, 5),
        Sym::Error => (24, 23),
        Sym::Component => (5, 7),
        Sym::Fn => (12, 3),
        Sym::Const => (14, 21),
        Sym::Local => (13, 6),
    }
}

fn uri_in(params: &Value) -> &str {
    params["textDocument"]["uri"].as_str().unwrap_or("")
}

fn offset(text: &str, position: &Value) -> usize {
    let line = position["line"].as_u64().unwrap_or(0) as usize;
    let character = position["character"].as_u64().unwrap_or(0) as usize;
    let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let mut units = 0;
    for (at, c) in text[start..].char_indices() {
        if units >= character || c == '\n' {
            return start + at;
        }
        units += c.len_utf16();
    }
    text.len()
}

fn diagnostic(sources: &[Source], diag: &Diag) -> Value {
    let mut span = diag.span;
    let mut message = diag.message.clone();
    if span.file != 0 {
        let source = &sources[span.file];
        let (line, _) = lex::line_col(&source.text, span.lo);
        let name = source.path.file_name().unwrap_or_default();
        message = format!("{}:{line}: {message}", name.to_string_lossy());
    }
    while span.file != 0 {
        span = sources[span.file].origin;
    }
    json!({
        "range": range(&sources[0].text, span),
        "severity": if diag.warning { 2 } else { 1 },
        "source": "skel",
        "message": message,
    })
}

fn uri_of(path: &Path) -> String {
    let encode = |byte: u8| match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
            (byte as char).to_string()
        }
        _ => format!("%{byte:02X}"),
    };
    let path: String = path.to_string_lossy().bytes().map(encode).collect();
    format!("file://{path}")
}

fn paths(state: &State) -> Vec<PathBuf> {
    let paths = state.sources.iter().map(|source| canonical(&source.path));
    paths.collect()
}
