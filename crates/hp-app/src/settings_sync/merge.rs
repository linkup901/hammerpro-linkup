//! CSEET: the part of the settings merge that only sees TOML values: what changed between two tables, putting a
//! change into a third one, lists that keep both sides' new entries and lists of named things that merge by name.

use toml::{Table, Value};

pub(crate) type KeyPath = Vec<String>;

/// One change between two tables: a value set (new or different) or a key that went away.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Op {
    Set(KeyPath, Value),
    Remove(KeyPath),
}

impl Op {
    pub(crate) fn path(&self) -> &[String] {
        match self {
            Op::Set(p, _) | Op::Remove(p) => p,
        }
    }

    /// The value the key has after the change (None: the key is gone).
    pub(crate) fn value(&self) -> Option<&Value> {
        match self {
            Op::Set(_, v) => Some(v),
            Op::Remove(_) => None,
        }
    }
}

/// What turns `base` into `cur`, key by key. Tables are entered, everything else (lists too) is one value.
pub(crate) fn diff(base: &Table, cur: &Table) -> Vec<Op> {
    let mut out = Vec::new();
    walk(base, cur, &mut Vec::new(), &mut out);
    out
}

fn walk(base: &Table, cur: &Table, path: &mut KeyPath, out: &mut Vec<Op>) {
    for (k, cv) in cur {
        path.push(k.clone());
        match (base.get(k), cv) {
            (Some(bv), _) if bv == cv => {}
            (Some(Value::Table(bt)), Value::Table(ct)) => walk(bt, ct, path, out),
            _ => out.push(Op::Set(path.clone(), cv.clone())),
        }
        path.pop();
    }
    for k in base.keys() {
        if !cur.contains_key(k) {
            path.push(k.clone());
            out.push(Op::Remove(path.clone()));
            path.pop();
        }
    }
}

pub(crate) fn get<'a>(t: &'a Table, path: &[String]) -> Option<&'a Value> {
    let (last, head) = path.split_last()?;
    let mut at = t;
    for k in head {
        at = at.get(k)?.as_table()?;
    }
    at.get(last)
}

/// Put one change into `t`. Missing tables on the way are made for a Set and left alone for a Remove.
pub(crate) fn apply(t: &mut Table, op: &Op) {
    let Some((last, head)) = op.path().split_last() else { return };
    let mut at = t;
    for k in head {
        let set = matches!(op, Op::Set(..));
        if !at.get(k).is_some_and(Value::is_table) {
            if !set {
                return;
            }
            at.insert(k.clone(), Value::Table(Table::new()));
        }
        let Some(Value::Table(next)) = at.get_mut(k) else { return };
        at = next;
    }
    match op {
        Op::Set(_, v) => {
            at.insert(last.clone(), v.clone());
        }
        Op::Remove(_) => {
            at.remove(last);
        }
    }
}

/// One path is the other or lies inside it.
pub(crate) fn related(a: &[String], b: &[String]) -> bool {
    let n = a.len().min(b.len());
    a[..n] == b[..n]
}

/// `path` is one of `set`, lies inside one or holds one.
pub(crate) fn touches(path: &[String], set: &[&[&str]]) -> bool {
    set.iter().any(|p| {
        let n = p.len().min(path.len());
        p[..n].iter().zip(&path[..n]).all(|(a, b)| *a == b.as_str())
    })
}

const ORDER: &str = "\u{1}order";

/// Lists of named things: merged by the name, so two windows that each add or change one keep both.
const KEYED: &[(&[&str], &str)] = &[
    (&["mod_profiles", "profiles"], "id"),
    (&["compile", "compilers"], "id"),
    (&["compile", "named_presets"], "name"),
    (&["compile", "profiles"], "name"),
];

fn slot<'a>(t: &'a mut Table, path: &[&str]) -> Option<&'a mut Value> {
    let (last, head) = path.split_last()?;
    let mut at = t;
    for k in head {
        at = at.get_mut(*k)?.as_table_mut()?;
    }
    at.get_mut(*last)
}

/// Turn the lists of named things into tables by name (with the order kept beside them), for [`diff`] and [`apply`].
/// A list with a missing or repeated name stays one value.
pub(crate) fn explode(mut t: Table) -> Table {
    for (path, key) in KEYED {
        let Some(v) = slot(&mut t, path) else { continue };
        let Value::Array(items) = v else { continue };
        let mut by_name = Table::new();
        let mut order = Vec::new();
        let ok = items.iter().all(|item| {
            let name = item.as_table().and_then(|e| e.get(*key)).and_then(Value::as_str).unwrap_or("");
            if name.is_empty() || name == ORDER || by_name.contains_key(name) {
                return false;
            }
            order.push(Value::String(name.to_owned()));
            by_name.insert(name.to_owned(), item.clone());
            true
        });
        if ok {
            by_name.insert(ORDER.to_owned(), Value::Array(order));
            *v = Value::Table(by_name);
        }
    }
    t
}

/// The reverse of [`explode`]. An entry that lost its name (one side removed it, the other changed a part) is
/// dropped: removing wins.
pub(crate) fn implode(mut t: Table) -> Table {
    for (path, key) in KEYED {
        let Some(v) = slot(&mut t, path) else { continue };
        let Value::Table(by_name) = v else { continue };
        let Some(Value::Array(order)) = by_name.remove(ORDER) else { continue };
        let mut items = Vec::new();
        let whole = |e: &Value, name: &str| e.as_table().and_then(|e| e.get(*key)).and_then(Value::as_str) == Some(name);
        for name in order.iter().filter_map(Value::as_str) {
            if let Some(e) = by_name.remove(name)
                && whole(&e, name)
            {
                items.push(e);
            }
        }
        for (name, e) in std::mem::take(by_name) {
            if whole(&e, &name) {
                items.push(e);
            }
        }
        *v = Value::Array(items);
    }
    t
}

/// Recently used lists (newest first): how many entries they keep. Both sides' new entries stay.
pub(crate) fn list_cap(path: &[String]) -> Option<usize> {
    let p: Vec<&str> = path.iter().map(String::as_str).collect();
    match p.as_slice() {
        ["recent_files"] => Some(12),
        ["browser", "recent_materials"] => Some(64),
        ["mod_profiles", "profiles", _, "recent_maps"] => Some(crate::mod_profiles::MAX_RECENT),
        _ => None,
    }
}

/// Mine first: my new entries, then theirs, then the old ones neither side removed.
pub(crate) fn merge_lists(base: Option<&Value>, mine: &Value, theirs: Option<&Value>, cap: usize) -> Value {
    let list = |v: Option<&Value>| v.and_then(Value::as_array).cloned().unwrap_or_default();
    let (base, theirs) = (list(base), list(theirs));
    let Some(mine) = mine.as_array() else { return mine.clone() };
    let mut out: Vec<Value> = Vec::new();
    let mut push = |v: &Value| {
        if !out.contains(v) {
            out.push(v.clone());
        }
    };
    mine.iter().filter(|v| !base.contains(v)).for_each(&mut push);
    theirs.iter().filter(|v| !base.contains(v)).for_each(&mut push);
    mine.iter().filter(|v| base.contains(v) && theirs.contains(v)).for_each(&mut push);
    out.truncate(cap);
    Value::Array(out)
}