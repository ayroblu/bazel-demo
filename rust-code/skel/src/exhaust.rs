use crate::check::Ty;

#[derive(Clone, Debug)]
pub enum P {
    Wild,
    Ctor(String, Vec<P>),
}

pub type Ctors<'a> = &'a dyn Fn(&Ty) -> Option<Vec<(String, Vec<Ty>)>>;

pub fn missing(ctors: Ctors, rows: &[Vec<P>], tys: &[Ty]) -> Option<Vec<P>> {
    let Some((first, rest)) = tys.split_first() else {
        return rows.is_empty().then(Vec::new);
    };
    let heads = heads(rows);
    match ctors(first) {
        Some(all) if all.iter().all(|(name, _)| heads.contains(&name.as_str())) => {
            all.iter().find_map(|(name, args)| {
                let tys: Vec<Ty> = args.iter().chain(rest).cloned().collect();
                let mut witness = missing(ctors, &specialize(rows, name, args.len()), &tys)?;
                let tail = witness.split_off(args.len());
                Some(
                    std::iter::once(P::Ctor(name.clone(), witness))
                        .chain(tail)
                        .collect(),
                )
            })
        }
        all => {
            let tail = missing(ctors, &default(rows), rest)?;
            let head = all
                .filter(|_| !heads.is_empty())
                .and_then(|all| {
                    all.into_iter()
                        .find(|(name, _)| !heads.contains(&name.as_str()))
                })
                .map_or(P::Wild, |(name, args)| {
                    P::Ctor(name, vec![P::Wild; args.len()])
                });
            Some(std::iter::once(head).chain(tail).collect())
        }
    }
}

pub fn useful(ctors: Ctors, rows: &[Vec<P>], row: &[P], tys: &[Ty]) -> bool {
    let Some((first, rest)) = row.split_first() else {
        return rows.is_empty();
    };
    match first {
        P::Ctor(name, args) => {
            let arg_tys = ctors(&tys[0])
                .and_then(|all| all.into_iter().find(|(found, _)| found == name))
                .map_or_else(|| vec![Ty::Unknown; args.len()], |(_, tys)| tys);
            let tys: Vec<Ty> = arg_tys.iter().chain(&tys[1..]).cloned().collect();
            let row: Vec<P> = args.iter().chain(rest).cloned().collect();
            useful(ctors, &specialize(rows, name, args.len()), &row, &tys)
        }
        P::Wild => {
            let heads = heads(rows);
            match ctors(&tys[0]) {
                Some(all) if all.iter().all(|(name, _)| heads.contains(&name.as_str())) => {
                    all.iter().any(|(name, args)| {
                        let tys: Vec<Ty> = args.iter().chain(&tys[1..]).cloned().collect();
                        let row: Vec<P> = std::iter::repeat_n(P::Wild, args.len())
                            .chain(rest.iter().cloned())
                            .collect();
                        useful(ctors, &specialize(rows, name, args.len()), &row, &tys)
                    })
                }
                _ => useful(ctors, &default(rows), rest, &tys[1..]),
            }
        }
    }
}

pub fn show(pattern: &P) -> String {
    match pattern {
        P::Wild => "_".to_string(),
        P::Ctor(name, args) => {
            let inner = args.iter().map(show).collect::<Vec<_>>().join(", ");
            match (name.as_str(), args.is_empty()) {
                ("()", _) => format!("({inner})"),
                (_, true) => name.clone(),
                (_, false) => format!("{name}({inner})"),
            }
        }
    }
}

fn heads(rows: &[Vec<P>]) -> Vec<&str> {
    rows.iter()
        .filter_map(|row| match &row[0] {
            P::Ctor(name, _) => Some(name.as_str()),
            P::Wild => None,
        })
        .collect()
}

fn specialize(rows: &[Vec<P>], name: &str, arity: usize) -> Vec<Vec<P>> {
    rows.iter()
        .filter_map(|row| {
            let args = match &row[0] {
                P::Wild => vec![P::Wild; arity],
                P::Ctor(found, args) if found == name => args.clone(),
                P::Ctor(..) => return None,
            };
            Some(args.into_iter().chain(row[1..].iter().cloned()).collect())
        })
        .collect()
}

fn default(rows: &[Vec<P>]) -> Vec<Vec<P>> {
    rows.iter()
        .filter(|row| matches!(row[0], P::Wild))
        .map(|row| row[1..].to_vec())
        .collect()
}
