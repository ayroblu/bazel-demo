mod ast;
mod check;
mod exhaust;
mod lex;
mod page;
mod parse;
mod seq;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use ast::{ActorDecl, File, Reference};
use check::Diag;

const USAGE: &str = "usage:
  skel check [--no-refs] [--repo NAME=DIR]... FILE...
      type-check specs; exit 1 on any error
      --no-refs         skip the `@` references
      --repo NAME=DIR   where the repo behind `@ \"NAME:path#text\"` is checked out
  skel seq [--json] FILE [COMPONENT.]FN
      print a Mermaid sequence diagram of FN
      --json            print the same flow as a tree, for other renderers
  skel seq --html FILE [[COMPONENT.]FN]...
      print a page that draws each FN next to the spec, or every entry fn of FILE";

struct Source {
    path: PathBuf,
    text: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ok = match args.as_slice() {
        ["check", rest @ ..] => check_files(rest),
        ["seq", "--html", path, names @ ..] => html(path, names),
        ["seq", "--json", path, name] => sequence(path, name, true),
        ["seq", path, name] => sequence(path, name, false),
        _ => {
            eprintln!("{USAGE}");
            false
        }
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn check_files(args: &[&str]) -> bool {
    let mut refs = Some(Vec::new());
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (*arg, &mut refs) {
            ("--no-refs", _) => refs = None,
            ("--repo", repos) => {
                let Some((name, dir)) = args.next().and_then(|repo| repo.split_once('=')) else {
                    eprintln!("{USAGE}");
                    return false;
                };
                repos.iter_mut().for_each(|repos| repos.push((name, dir)));
            }
            (path, _) => paths.push(path),
        }
    }
    if paths.is_empty() {
        eprintln!("{USAGE}");
        return false;
    }
    paths
        .iter()
        .map(|path| check_file(path, refs.as_deref()))
        .fold(true, |all, ok| all && ok)
}

fn check_file(path: &str, repos: Option<&[(&str, &str)]>) -> bool {
    let Some((sources, file)) = load(path) else {
        return false;
    };
    let mut diags = check::check(&file);
    if let Some(repos) = repos {
        diags.extend(references(&file, &sources, repos));
    }
    for diag in &diags {
        let level = if diag.warning { "warning" } else { "error" };
        report(&sources, diag.span, level, &diag.message);
    }
    let errors = diags.iter().filter(|diag| !diag.warning).count();
    if errors == 0 {
        let methods: usize = file.actors.iter().map(|actor| actor.methods.len()).sum();
        println!(
            "{path}: ok ({} types, {} components, {} fns)",
            file.types.len(),
            file.actors.len(),
            file.fns.len() + methods
        );
    }
    errors == 0
}

fn sequence(path: &str, name: &str, json: bool) -> bool {
    let Some((sources, file)) = load(path) else {
        return false;
    };
    let (paths, texts) = split(sources);
    let diagram = seq::sequence(&file, &texts, name)
        .map_err(|message| eprintln!("{path}: error: {message}"))
        .map(|diagram| match json {
            true => print!("{}", diagram.json(&paths)),
            false => print!("{}", diagram.mermaid()),
        });
    diagram.is_ok()
}

fn html(path: &str, names: &[&str]) -> bool {
    let Some((sources, file)) = load(path) else {
        return false;
    };
    let (paths, texts) = split(sources);
    let page = page::page(&file, &paths, &texts, names)
        .map_err(|message| eprintln!("{path}: error: {message}"))
        .map(|page| print!("{page}"));
    page.is_ok()
}

fn load(root: &str) -> Option<(Vec<Source>, File)> {
    let mut sources: Vec<Source> = Vec::new();
    let mut seen = vec![canonical(Path::new(root))];
    let mut pending = vec![PathBuf::from(root)];
    let mut merged = File::default();
    while sources.len() < pending.len() {
        let index = sources.len();
        let path = pending[index].clone();
        let text = fs::read_to_string(&path)
            .map_err(|err| eprintln!("{}: error: {err}", path.display()))
            .ok()?;
        let parsed = parse::parse(&text, index);
        sources.push(Source { path, text });
        let file = parsed
            .map_err(|(span, message)| report(&sources, span, "error", &message))
            .ok()?;
        for (import, _) in &file.imports {
            let target = sources[index]
                .path
                .parent()
                .unwrap_or(Path::new("."))
                .join(import);
            if !seen.contains(&canonical(&target)) {
                seen.push(canonical(&target));
                pending.push(target);
            }
        }
        merged.types.extend(file.types);
        merged.errors.extend(file.errors);
        for actor in file.actors {
            let same =
                |found: &&mut ActorDecl| found.name == actor.name && found.kind == actor.kind;
            match merged.actors.iter_mut().find(same) {
                Some(found) => {
                    found.methods.extend(actor.methods);
                    found.references.extend(actor.references);
                }
                None => merged.actors.push(actor),
            }
        }
        merged.consts.extend(file.consts);
        merged.fns.extend(file.fns);
    }
    Some((sources, merged))
}

fn references(file: &File, sources: &[Source], repos: &[(&str, &str)]) -> Vec<Diag> {
    let methods = file.actors.iter().flat_map(|actor| &actor.methods);
    let all = file
        .types
        .iter()
        .map(|decl| &decl.references)
        .chain(file.actors.iter().map(|decl| &decl.references))
        .chain(file.fns.iter().chain(methods).map(|decl| &decl.references));
    all.flatten()
        .filter_map(|reference| broken(reference, &sources[reference.span.file].path, repos))
        .collect()
}

fn report(sources: &[Source], span: lex::Span, level: &str, message: &str) {
    let source = &sources[span.file];
    let (line, col) = lex::line_col(&source.text, span.lo);
    eprintln!("{}:{line}:{col}: {level}: {message}", source.path.display());
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn broken(reference: &Reference, spec: &Path, repos: &[(&str, &str)]) -> Option<Diag> {
    let (target, symbol) = reference
        .target
        .split_once('#')
        .unwrap_or((&reference.target, ""));
    let file = match target.split_once(':') {
        Some((repo, path)) => {
            let (_, dir) = repos.iter().find(|(name, _)| *name == repo)?;
            Path::new(dir).join(path)
        }
        None => spec.parent().unwrap_or(Path::new(".")).join(target),
    };
    let message = match fs::read_to_string(file) {
        Ok(text) if text.contains(symbol) => return None,
        Ok(_) => format!("{target} does not mention {symbol}"),
        Err(err) => format!("cannot read {target}: {err}"),
    };
    Some(Diag {
        span: reference.span,
        message,
        warning: false,
    })
}

fn split(sources: Vec<Source>) -> (Vec<String>, Vec<String>) {
    sources
        .into_iter()
        .map(|source| (source.path.display().to_string(), source.text))
        .unzip()
}
