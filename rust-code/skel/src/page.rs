use crate::ast::File;
use crate::seq::{self, quote};

const TEMPLATE: &str = include_str!("page.html");

pub fn page(
    file: &File,
    paths: &[String],
    texts: &[String],
    names: &[&str],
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
            "{{\"id\":{},\"group\":{},\"about\":{},\"flow\":{},\"mermaid\":{}}}",
            quote(name),
            quote(group),
            quote(&about(&texts[source], line)),
            diagram.json(paths).trim_end(),
            quote(&diagram.mermaid())
        ));
    }
    let sources: Vec<String> = paths
        .iter()
        .zip(texts)
        .map(|(path, text)| format!("{{\"name\":{},\"text\":{}}}", quote(path), quote(text)))
        .collect();
    let title = format!("skel: {}", base(&paths[0]))
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let (head, rest) = TEMPLATE
        .split_once("/*__FLOWS__*/[]")
        .unwrap_or((TEMPLATE, ""));
    let (middle, tail) = rest.split_once("/*__SOURCES__*/[]").unwrap_or((rest, ""));
    Ok(format!(
        "{}{}{middle}{}{tail}",
        head.replace("__TITLE__", &title),
        embed(&format!("[{}]", flows.join(","))),
        embed(&format!("[{}]", sources.join(",")))
    ))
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

fn about(text: &str, line: usize) -> String {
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

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn embed(json: &str) -> String {
    json.replace("</", "<\\/")
}
