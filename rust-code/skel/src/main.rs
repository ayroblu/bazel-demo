mod ast;
mod check;
mod diff;
mod exhaust;
mod index;
mod lex;
mod lsp;
mod page;
mod parse;
mod seq;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs, io};

use ast::{ActorDecl, File, Reference};
use check::Diag;
use lex::Span;

const USAGE: &str = "usage:
  skel check [--no-refs] [--repo NAME=DIR]... FILE...
      type-check specs; exit 1 on any error
      --no-refs         skip the `@` references
      --repo NAME=DIR   where the repo behind `@ \"NAME:path#text\"` is checked out
  skel seq [--json] FILE [COMPONENT.]FN
      print a Mermaid sequence diagram of FN
      --json            print the same flow as a tree, for other renderers
  skel seq --html FILE [[COMPONENT.]FN]...
      print a page that draws each FN next to the spec, or every entry fn of FILE
  skel diff [--html] BEFORE AFTER
      say what changed between two versions of a spec, and which flows it reaches
      BEFORE            the older root file, or a directory that holds it under AFTER's name
      --html            print a page: the changes, then every flow with its changed steps marked
  skel lsp [--no-refs] [--repo NAME=DIR]...
      serve the Language Server Protocol on stdin and stdout, for an editor";

pub struct Source {
    pub path: PathBuf,
    pub text: String,
    pub origin: Span,
}

pub type Repos<'a> = &'a [(&'a str, &'a str)];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ok = match args.as_slice() {
        ["check", rest @ ..] => check_files(rest),
        ["lsp", rest @ ..] => serve(rest),
        ["diff", "--html", before, after] => compare(before, after, true),
        ["diff", before, after] => compare(before, after, false),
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

pub fn load(
    root: &Path,
    text: String,
    read: &dyn Fn(&Path) -> io::Result<String>,
) -> (Vec<Source>, Result<File, lex::Error>) {
    let mut sources = vec![Source {
        path: root.to_path_buf(),
        text,
        origin: Span::default(),
    }];
    let mut seen = vec![canonical(root)];
    let mut merged = File::default();
    let mut index = 0;
    while index < sources.len() {
        let file = match parse::parse(&sources[index].text, index) {
            Ok(file) => file,
            Err(error) => return (sources, Err(error)),
        };
        for (import, span) in &file.imports {
            let target = sources[index]
                .path
                .parent()
                .unwrap_or(Path::new("."))
                .join(import);
            if seen.contains(&canonical(&target)) {
                continue;
            }
            seen.push(canonical(&target));
            match read(&target) {
                Ok(text) => sources.push(Source {
                    path: target,
                    text,
                    origin: *span,
                }),
                Err(err) => {
                    let error = (*span, format!("cannot read {import}: {err}"));
                    return (sources, Err(error));
                }
            }
        }
        merged.imports.extend(file.imports);
        merged.types.extend(file.types);
        merged.errors.extend(file.errors);
        for actor in file.actors {
            let same =
                |found: &&mut ActorDecl| found.name == actor.name && found.kind == actor.kind;
            match merged.actors.iter_mut().find(same) {
                Some(found) => {
                    let clash = match (&found.guard, &actor.guard, &found.key, &actor.key) {
                        (Some((first, _)), Some((second, at)), _, _) if first != second => {
                            Some((*at, format!("{} already has the guard {first}", found.name)))
                        }
                        (_, _, Some(first), Some(second)) if first.name != second.name => Some((
                            second.span,
                            format!("{} is already per {}", found.name, first.name),
                        )),
                        _ => None,
                    };
                    if let Some(error) = clash {
                        return (sources, Err(error));
                    }
                    found.guard = found.guard.take().or(actor.guard);
                    found.key = found.key.take().or(actor.key);
                    found.repeats.push(actor.span);
                    found.fields.extend(actor.fields);
                    found.methods.extend(actor.methods);
                    found.references.extend(actor.references);
                }
                None => merged.actors.push(actor),
            }
        }
        merged.consts.extend(file.consts);
        merged.fns.extend(file.fns);
        index += 1;
    }
    for actor in &mut merged.actors {
        if let Err(error) = parse::guard(actor) {
            return (sources, Err(error));
        }
    }
    (sources, Ok(merged))
}

pub fn references(file: &File, sources: &[Source], repos: Repos) -> Vec<Diag> {
    all_references(file)
        .filter_map(|reference| broken(reference, &sources[reference.span.file].path, repos))
        .collect()
}

pub fn all_references(file: &File) -> impl Iterator<Item = &Reference> {
    let methods = file.actors.iter().flat_map(|actor| &actor.methods);
    let fields = file.actors.iter().flat_map(|actor| &actor.fields);
    file.types
        .iter()
        .map(|decl| &decl.references)
        .chain(fields.map(|field| &field.references))
        .chain(file.actors.iter().map(|decl| &decl.references))
        .chain(file.fns.iter().chain(methods).map(|decl| &decl.references))
        .flatten()
}

pub fn locate<'a>(
    reference: &'a Reference,
    spec: &Path,
    repos: Repos,
) -> Option<(&'a str, &'a str, PathBuf)> {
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
    Some((target, symbol, file))
}

pub fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn check_files(args: &[&str]) -> bool {
    let Some((repos, paths)) = options(args).filter(|(_, paths)| !paths.is_empty()) else {
        eprintln!("{USAGE}");
        return false;
    };
    paths
        .iter()
        .map(|path| check_file(path, repos.as_deref()))
        .fold(true, |all, ok| all && ok)
}

fn serve(args: &[&str]) -> bool {
    match options(args) {
        Some((repos, paths)) if paths.is_empty() => lsp::run(repos.as_deref()),
        _ => {
            eprintln!("{USAGE}");
            false
        }
    }
}

fn html(path: &str, names: &[&str]) -> bool {
    let Some((sources, file)) = open(path) else {
        return false;
    };
    let checked = check::check(&file);
    let index = index::index(&file, &sources, checked.types, checked.binds);
    let links = page::links(&index, &sources);
    let parts = page::parts(&file, &sources);
    let (paths, texts) = split(sources);
    let page = page::page(&file, &paths, &texts, names, &links, &parts, "null")
        .map_err(|message| eprintln!("{path}: error: {message}"))
        .map(|page| print!("{page}"));
    page.is_ok()
}

fn compare(before: &str, after: &str, html: bool) -> bool {
    let before = match Path::new(before).is_dir() {
        true => Path::new(before).join(Path::new(after).file_name().unwrap_or_default()),
        false => PathBuf::from(before),
    };
    let before = before.display().to_string();
    let (Some(old), Some(new)) = (open(&before), open(after)) else {
        let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
        eprintln!(
            "the two specs could not both be read, so this is the text that differs, not what it means"
        );
        for (op, line) in diff::lines(&read(&before), &read(after)) {
            if op != ' ' {
                println!("{op} {line}");
            }
        }
        return false;
    };
    for (path, file) in [(before.as_str(), &old.1), (after, &new.1)] {
        let errors = check::check(file)
            .diags
            .iter()
            .filter(|diag| !diag.warning)
            .count();
        if errors > 0 {
            eprintln!(
                "{path}: warning: fails `skel check` ({errors} errors), so the comparison may be off"
            );
        }
    }
    let old = diff::Spec {
        sources: old.0,
        file: old.1,
    };
    let mut new = diff::Spec {
        sources: new.0,
        file: new.1,
    };
    let report = diff::compare(&old, &new);
    if !html {
        print!("{}", diff::text(&report));
        return true;
    }
    let checked = check::check(&new.file);
    let index = index::index(&new.file, &new.sources, checked.types, checked.binds);
    let links = page::links(&index, &new.sources);
    let parts = page::parts(&new.file, &new.sources);
    diff::inject(&mut new.file, &report.ghosts);
    let touched = diff::touched(&report);
    let names: Vec<&str> = touched.iter().map(String::as_str).collect();
    let (paths, texts) = split(new.sources);
    let page = page::page(
        &new.file,
        &paths,
        &texts,
        &names,
        &links,
        &parts,
        &diff::json(&report),
    )
    .map_err(|message| eprintln!("{after}: error: {message}"))
    .map(|page| print!("{page}"));
    page.is_ok()
}

fn sequence(path: &str, name: &str, json: bool) -> bool {
    let Some((sources, file)) = open(path) else {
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

fn options<'a>(args: &[&'a str]) -> Option<(Option<Vec<(&'a str, &'a str)>>, Vec<&'a str>)> {
    let mut repos = Some(Vec::new());
    let mut paths = Vec::new();
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        match arg {
            "--no-refs" => repos = None,
            "--repo" => {
                let repo = args.next()?.split_once('=')?;
                repos.iter_mut().for_each(|repos| repos.push(repo));
            }
            path => paths.push(path),
        }
    }
    Some((repos, paths))
}

fn check_file(path: &str, repos: Option<Repos>) -> bool {
    let Some((sources, file)) = open(path) else {
        return false;
    };
    let mut diags = check::check(&file).diags;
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

fn open(path: &str) -> Option<(Vec<Source>, File)> {
    let text = fs::read_to_string(path)
        .map_err(|err| eprintln!("{path}: error: {err}"))
        .ok()?;
    let (sources, file) = load(Path::new(path), text, &|path| fs::read_to_string(path));
    let file = file
        .map_err(|(span, message)| report(&sources, span, "error", &message))
        .ok()?;
    Some((sources, file))
}

fn report(sources: &[Source], span: Span, level: &str, message: &str) {
    let source = &sources[span.file];
    let (line, col) = lex::line_col(&source.text, span.lo);
    eprintln!("{}:{line}:{col}: {level}: {message}", source.path.display());
}

fn split(sources: Vec<Source>) -> (Vec<String>, Vec<String>) {
    sources
        .into_iter()
        .map(|source| (source.path.display().to_string(), source.text))
        .unzip()
}

fn broken(reference: &Reference, spec: &Path, repos: Repos) -> Option<Diag> {
    let (target, symbol, file) = locate(reference, spec, repos)?;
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
