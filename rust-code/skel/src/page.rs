use std::collections::HashMap;

use crate::Source;
use crate::ast::{Callee, Expr, ExprKind, File, Kind, Node, walk_block};
use crate::index::{self, Index};
use crate::lex;
use crate::seq::{self, quote};

const TEMPLATE: &str = include_str!("page.html");

pub fn page(
    file: &File,
    paths: &[String],
    texts: &[String],
    names: &[&str],
    links: &str,
    parts: &str,
    diff: &str,
) -> Result<String, String> {
    let entries = entries(file);
    let names: Vec<&str> = match names {
        [] => entries.iter().map(String::as_str).collect(),
        names => names.to_vec(),
    };
    if names.is_empty() {
        return Err("no entry fn with a body to draw: name a fn".to_string());
    }
    let mut flows = Vec::new();
    for name in names {
        let diagram = seq::sequence(file, texts, name)?;
        let (source, line) = diagram.declared();
        let group = name.split_once('.').map_or("", |(owner, _)| owner);
        flows.push(format!(
            "{{\"id\":{},\"group\":{},\"about\":{},\"flow\":{}}}",
            quote(name),
            quote(group),
            quote(&match diagram.every() {
                Some(every) => format!("Runs every {every}. {}", about(&texts[source], line)),
                None => about(&texts[source], line),
            }),
            diagram.json(paths).trim_end()
        ));
    }
    let sources: Vec<String> = paths
        .iter()
        .zip(texts)
        .map(|(path, text)| format!("{{\"name\":{},\"text\":{}}}", quote(path), quote(text)))
        .collect();
    let word = if diff == "null" { "skel" } else { "skel diff" };
    let title = format!("{word}: {}", base(&paths[0]))
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let (head, rest) = TEMPLATE
        .split_once("/*__FLOWS__*/[]")
        .unwrap_or((TEMPLATE, ""));
    let (middle, rest) = rest.split_once("/*__SOURCES__*/[]").unwrap_or((rest, ""));
    let (between, rest) = rest.split_once("/*__LINKS__*/{}").unwrap_or((rest, ""));
    let (after, rest) = rest.split_once("/*__PARTS__*/[]").unwrap_or((rest, ""));
    let (last, tail) = rest.split_once("/*__DIFF__*/null").unwrap_or((rest, ""));
    Ok(format!(
        "{}{}{middle}{}{between}{}{after}{}{last}{}{tail}",
        head.replace("__TITLE__", &title),
        embed(&format!("[{}]", flows.join(","))),
        embed(&format!("[{}]", sources.join(","))),
        embed(links),
        embed(parts),
        embed(diff)
    ))
}

pub fn parts(file: &File, sources: &[Source]) -> String {
    let place = |span: lex::Span| {
        let text = &sources[span.file].text;
        let (line, _) = lex::line_col(text, span.lo);
        format!(
            "\"file\":{},\"line\":{line},\"about\":{}",
            span.file,
            quote(&about(text, line))
        )
    };
    let reach = reach(file);
    let parts: Vec<String> = file
        .actors
        .iter()
        .map(|actor| {
            let kind = match actor.kind {
                Kind::Actor => "actor",
                Kind::Store => "store",
                Kind::Client => "client",
                Kind::Service => "service",
            };
            let per = actor.key.as_ref().map_or(String::new(), |key| {
                format!("{}: {}", key.name, seq::type_text(&key.ty))
            });
            let state: Vec<String> = actor
                .fields
                .iter()
                .map(|field| {
                    format!(
                        "{{\"name\":{},\"ty\":{},\"saved\":{},{}}}",
                        quote(&field.name),
                        quote(&seq::type_text(&field.ty)),
                        field.saved,
                        place(field.span)
                    )
                })
                .collect();
            let fns: Vec<String> = actor
                .methods
                .iter()
                .map(|method| {
                    let sig = &method.sig;
                    let every = sig.every.as_ref().map_or("", |every| {
                        &sources[every.span.file].text[every.span.lo..every.span.hi]
                    });
                    let calls: Vec<String> = reach[&(actor.name.as_str(), sig.name.as_str())]
                        .iter()
                        .map(|(to, name)| format!("[{},{}]", quote(to), quote(name)))
                        .collect();
                    format!(
                        "{{\"name\":{},\"entry\":{},\"body\":{},\"every\":{},{},\"calls\":[{}]}}",
                        quote(&sig.name),
                        method.entry,
                        method.body.is_some(),
                        quote(every),
                        place(sig.span),
                        calls.join(",")
                    )
                })
                .collect();
            format!(
                "{{\"name\":{},\"kind\":\"{kind}\",\"per\":{},{},\"state\":[{}],\"fns\":[{}]}}",
                quote(&actor.name),
                quote(&per),
                place(actor.span),
                state.join(","),
                fns.join(",")
            )
        })
        .collect();
    format!("[{}]", parts.join(","))
}

pub fn links(index: &Index, sources: &[Source]) -> String {
    let mut ids: HashMap<lex::Span, usize> = HashMap::new();
    let mut defs = Vec::new();
    let mut uses = vec![Vec::new(); sources.len()];
    let column = |text: &str, offset: usize| {
        let start = text[..offset].rfind('\n').map_or(0, |nl| nl + 1);
        text[start..offset].encode_utf16().count()
    };
    let mut sorted: Vec<_> = index.uses.iter().filter(|(at, def)| at != def).collect();
    sorted.sort_by_key(|(at, _)| (at.file, at.lo));
    sorted.dedup_by_key(|(at, _)| (at.file, at.lo));
    for (at, def) in sorted {
        let Some((code, about)) = index::describe(index, sources, *def) else {
            continue;
        };
        let id = *ids.entry(*def).or_insert_with(|| {
            let (line, _) = lex::line_col(&sources[def.file].text, def.lo);
            let (code, about) = (quote(&code), quote(&about));
            defs.push(format!("[{},{line},{code},{about}]", def.file));
            defs.len() - 1
        });
        let text = &sources[at.file].text;
        let (line, _) = lex::line_col(text, at.lo);
        let (from, to) = (column(text, at.lo), column(text, at.hi));
        uses[at.file].push(format!("[{line},{from},{to},{id}]"));
    }
    let uses: Vec<String> = uses
        .iter()
        .map(|file| format!("[{}]", file.join(",")))
        .collect();
    format!(
        "{{\"defs\":[{}],\"uses\":[{}]}}",
        defs.join(","),
        uses.join(",")
    )
}

pub fn about(text: &str, line: usize) -> String {
    let above = text
        .lines()
        .take(line.saturating_sub(1))
        .collect::<Vec<_>>();
    let mut comment: Vec<&str> = above
        .iter()
        .rev()
        .map(|line| line.trim())
        .filter(|line| !line.starts_with('@'))
        .map_while(|line| line.strip_prefix("//"))
        .map(str::trim)
        .collect();
    comment.reverse();
    comment.join(" ")
}

fn entries(file: &File) -> Vec<String> {
    let mut names = Vec::new();
    for actor in &file.actors {
        let drawn = actor
            .methods
            .iter()
            .filter(|method| method.entry && method.body.is_some() && method.sig.span.file == 0);
        names.extend(drawn.map(|method| format!("{}.{}", actor.name, method.sig.name)));
    }
    names
}

type Key<'a> = (&'a str, &'a str);

fn reach(file: &File) -> HashMap<Key<'_>, Vec<Key<'_>>> {
    let mut direct: HashMap<Key, Vec<Key>> = HashMap::new();
    let mut inner: HashMap<Key, Vec<Key>> = HashMap::new();
    let mut keys = Vec::new();
    let owned = file.actors.iter().flat_map(|actor| {
        actor
            .methods
            .iter()
            .map(move |decl| (actor.name.as_str(), decl))
    });
    for (owner, decl) in file.fns.iter().map(|decl| ("", decl)).chain(owned) {
        let key = (owner, decl.sig.name.as_str());
        keys.push(key);
        let sibling = |name: &str| {
            file.actors.iter().any(|actor| {
                actor.name == owner && actor.methods.iter().any(|found| found.sig.name == name)
            })
        };
        walk_block(decl.body.as_deref().unwrap_or(&[]), &mut |node| {
            let Node::Expr(Expr {
                kind: ExprKind::Call { callee, .. },
                ..
            }) = node
            else {
                return;
            };
            match callee {
                Callee::Method(actor, method) if actor != owner => {
                    direct.entry(key).or_default().push((actor, method))
                }
                Callee::Method(_, name) => inner.entry(key).or_default().push((owner, name)),
                Callee::Fn(name) if sibling(name) => {
                    inner.entry(key).or_default().push((owner, name))
                }
                Callee::Fn(name) => inner.entry(key).or_default().push(("", name)),
            }
        });
    }
    let mut all = HashMap::new();
    for key in keys {
        let (mut seen, mut found, mut at) = (vec![key], Vec::new(), 0);
        while at < seen.len() {
            let from = seen[at];
            at += 1;
            for call in direct.get(&from).into_iter().flatten() {
                if !found.contains(call) {
                    found.push(*call);
                }
            }
            for next in inner.get(&from).into_iter().flatten() {
                if !seen.contains(next) {
                    seen.push(*next);
                }
            }
        }
        all.insert(key, found);
    }
    all
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn embed(json: &str) -> String {
    json.replace("</", "<\\/")
}
