//! Three-way merge of concurrent, disjoint changes. A layer is the unit of editing.
//! A SlotMap can reuse a vacant index, so preserve one side's exact allocation state.
//! When both sides changed the structure differently there is no safe implicit order.
use crate::scene::Scene;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Merges both sides' changes to a list, item by item. Where both changed the same item, `mine`
/// stays and the flag is true. Items that share an id are told apart by their order.
pub fn merge_items<T: Clone + PartialEq>(base: &[T], mine: &[T], theirs: &[T], id: fn(&T) -> &str) -> (Vec<T>, bool) {
    let keyed = |items: &[T]| -> Vec<(String, usize)> {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        items
            .iter()
            .map(|item| {
                let n = seen.entry(id(item)).or_default();
                *n += 1;
                (id(item).to_owned(), *n)
            })
            .collect()
    };
    let (base_ids, my_ids, their_ids) = (keyed(base), keyed(mine), keyed(theirs));
    let find = |ids: &[(String, usize)], items| -> HashMap<(String, usize), &T> { ids.iter().cloned().zip(items).collect() };
    let (was, ours, others) = (find(&base_ids, base), find(&my_ids, mine), find(&their_ids, theirs));
    // Items keep my order, unless only the other side reordered them.
    let (first, then) = if my_ids == base_ids { (&their_ids, &my_ids) } else { (&my_ids, &their_ids) };
    let (mut out, mut both, mut done) = (Vec::new(), false, HashSet::new());
    for key in first.iter().chain(then) {
        if !done.insert(key) {
            continue;
        }
        let (before, my, their) = (was.get(key), ours.get(key), others.get(key));
        let keep = *choose(&before, &my, &their).unwrap_or_else(|| {
            both = true;
            &my
        });
        out.extend(keep.map(|item| (*item).clone()));
    }
    (out, both)
}

/// Keeps `bytes` as `.atomic-history/<folder>/<name>-<time>.<extension>`. Atomic never removes
/// these. `file` is the path inside the project, such as `board.json`.
pub fn keep_copy(root: &Path, folder: &str, file: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let flat = file.replace('/', "-");
    let (name, ext) = flat.rsplit_once('.').unwrap_or((&flat, "bak"));
    let path = root
        .join(".atomic-history")
        .join(folder)
        .join(format!("{name}-{}.{ext}", crate::encoding::history_key()));
    crate::pack::atomic_write(&path, bytes)?;
    Ok(path)
}

/// Merges two sides' changes to a JSON document, field by field. Where both changed the same
/// field, `mine` stays and the flag is true.
pub fn merge_json(base: Option<&Value>, mine: &Value, theirs: &Value) -> (Value, bool) {
    if let (Some(Value::Object(b)), Value::Object(m), Value::Object(t)) = (base, mine, theirs) {
        let (mut out, mut both) = (serde_json::Map::new(), false);
        for key in m.keys().chain(t.keys().filter(|k| !m.contains_key(*k))) {
            let (was, my, their) = (b.get(key), m.get(key), t.get(key));
            let value = match (choose(&was, &my, &their), my, their) {
                (Some(side), ..) => side.cloned(),
                (None, Some(my), Some(their)) => {
                    let (value, clash) = merge_json(was, my, their);
                    both |= clash;
                    Some(value)
                }
                (None, ..) => {
                    both = true;
                    my.cloned()
                }
            };
            out.extend(value.map(|v| (key.clone(), v)));
        }
        return (Value::Object(out), both);
    }
    match base.map_or_else(|| (mine == theirs).then_some(mine), |b| choose(b, mine, theirs)) {
        Some(side) => (side.clone(), false),
        None => (mine.clone(), true),
    }
}

pub fn same(left: &Scene, right: &Scene) -> bool {
    left.project_id == right.project_id
        && left.order == right.order
        && left.media_refs == right.media_refs
        && left.components == right.components
        && left.libraries == right.libraries
        && left.proto_vars == right.proto_vars
        && left.deck_manifest == right.deck_manifest
        && left.datasets == right.datasets
        && left
            .order
            .iter()
            .all(|&id| left.nodes.get(id) == right.nodes.get(id))
}

pub fn choose<'a, T: PartialEq>(base: &T, local: &'a T, remote: &'a T) -> Option<&'a T> {
    if local == remote || base == remote {
        Some(local)
    } else if local == base {
        Some(remote)
    } else {
        None
    }
}

pub fn merge(base: &Scene, local: &Scene, remote: &Scene) -> Result<Scene, String> {
    if base.project_id != local.project_id || base.project_id != remote.project_id {
        return Err("Different projects".into());
    }
    let order = choose(&base.order, &local.order, &remote.order)
        .ok_or("Both devices changed the layer structure")?;
    let mut next = if order == &local.order {
        local.clone()
    } else {
        remote.clone()
    };
    next.media_refs = choose(&base.media_refs, &local.media_refs, &remote.media_refs)
        .ok_or("Both devices changed the reference images")?
        .clone();
    next.components = choose(&base.components, &local.components, &remote.components)
        .ok_or("Both devices changed the component definitions")?
        .clone();
    next.libraries = choose(&base.libraries, &local.libraries, &remote.libraries)
        .ok_or("Both devices changed the linked libraries")?
        .clone();
    next.proto_vars = choose(&base.proto_vars, &local.proto_vars, &remote.proto_vars)
        .ok_or("Both devices changed the prototype variables")?
        .clone();
    next.deck_manifest = choose(&base.deck_manifest, &local.deck_manifest, &remote.deck_manifest)
        .ok_or("Both devices changed the deck pre-flight contract")?
        .clone();
    next.datasets = choose(&base.datasets, &local.datasets, &remote.datasets)
        .ok_or("Both devices changed the bound datasets")?
        .clone();
    // Include removed keys so a remote deletion cannot silently eat a local edit.
    for &id in base.order.iter().chain(order) {
        let (before, ours, theirs) = (
            base.nodes.get(id),
            local.nodes.get(id),
            remote.nodes.get(id),
        );
        let layer = choose(&before, &ours, &theirs).ok_or_else(|| {
            format!(
                "Both devices changed {}",
                before.or(ours).or(theirs).map_or("a layer", |n| n.label())
            )
        })?;
        match (next.nodes.get_mut(id), *layer) {
            (Some(slot), Some(node)) => {
                if slot != node {
                    *slot = node.clone()
                }
            }
            (None, None) => {}
            _ => return Err("Inconsistent layer structure".into()),
        }
    }
    next.validate()?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Node;

    #[test]
    fn list_items_merge_by_id_and_mine_wins() {
        let list = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        fn id(item: &String) -> &str {
            item.split(':').next().unwrap()
        }
        let merged = |b: &str, m: &str, t: &str| {
            let (out, both) = merge_items(&list(b), &list(m), &list(t), id);
            (out.join(" "), both)
        };
        assert_eq!(merged("a:1 b:1 c:1", "a:2 b:1 m:1", "a:1 b:3 c:1 t:1"), ("a:2 b:3 m:1 t:1".into(), false));
        assert_eq!(merged("a:1", "a:2", "a:3"), ("a:2".into(), true));
        assert_eq!(merged("a:1", "", "a:3"), ("".into(), true));
        assert_eq!(merged("a:1", "a:2", ""), ("a:2".into(), true));
        assert_eq!(merged("a:1 b:1", "a:2 b:1", "b:1 a:1"), ("b:1 a:2".into(), false), "their order");
        assert_eq!(merged("a:1 a:2", "a:1 a:2 m:1", "a:1 a:2 a:3"), ("a:1 a:2 m:1 a:3".into(), false), "repeated ids");
    }

    #[test]
    fn json_merges_field_by_field() {
        use serde_json::json;
        let base = json!({ "name": "A", "palette": { "bg": "#000", "ink": "#fff" }, "old": 1 });
        let mine = json!({ "name": "A", "palette": { "bg": "#111", "ink": "#fff" }, "old": 1 });
        let theirs = json!({ "name": "B", "palette": { "bg": "#000", "ink": "#eee", "new": "#123" } });
        let want = json!({ "name": "B", "palette": { "bg": "#111", "ink": "#eee", "new": "#123" } });
        assert_eq!(merge_json(Some(&base), &mine, &theirs), (want, false));
        let clash = json!({ "name": "C", "palette": { "bg": "#222", "ink": "#fff" }, "old": 1 });
        let (out, both) = merge_json(Some(&base), &mine, &clash);
        assert!(both && out["palette"]["bg"] == "#111" && out["name"] == "C");
    }

    #[test]
    fn disjoint_changes_survive_a_delete_or_reorder() {
        let mut base = Scene::default();
        let a = base.add(Node::new("Square", 0., 0.));
        let b = base.add(Node::new("Circle", 12., 15.));
        let mut local = base.clone();
        local.nodes[a].x += 25.;
        let mut remote = base.clone();
        remote.nodes[b].y -= 3.;
        remote.order.reverse();
        let merged = merge(&base, &local, &remote).unwrap();
        assert_eq!(merged.order, remote.order);
        assert_eq!(merged.nodes[a].x, 25.);
        assert_eq!(merged.nodes[b].y, 12.);
        assert!(same(&merged, &merge(&base, &remote, &local).unwrap()));
        remote.nodes.remove(b);
        remote.order.retain(|id| *id != b);
        let result = merge(&base, &local, &remote).unwrap();
        assert_eq!(result.nodes[a].x, 25.);
        assert!(!result.nodes.contains_key(b));
        remote.nodes.remove(a);
        remote.order.clear();
        assert!(merge(&base, &local, &remote).is_err());
    }
    #[test]
    fn conflicting_same_layer_and_colliding_ids_never_overwrite() {
        let mut base = Scene::default();
        let a = base.add(Node::new("Circle", 1., 1.));
        let mut local = base.clone();
        let mut remote = base.clone();
        local.nodes[a].x += 24.;
        remote.nodes[a].x -= 12.;
        assert!(merge(&base, &local, &remote).is_err());
        assert!(same(&merge(&base, &local, &local).unwrap(), &local));
        remote.nodes[a].x = 1.;
        assert_eq!(
            local.add(Node::new("Square", 0., 0.)),
            remote.add(Node::new("Triangle", 0., 0.))
        );
        assert!(merge(&base, &local, &remote).is_err());
        assert_eq!(base.nodes[a].x, 1.);
    }
    #[test]
    fn prototype_variables_and_libraries_survive_a_merge() {
        let mut base = Scene::default();
        let a = base.add(Node::new("Circle", 1., 1.));
        let mut vars = base.clone();
        vars.proto_vars.insert("plan".into(), serde_json::json!("pro"));
        vars.libraries.push(crate::scene::LinkedLibrary {
            id: "kit".into(), name: "Kit".into(), path: "../kit".into(), sync_style: true, sync_components: true, sync_moodboard: false, last_synced_ms: 1,
        });
        let mut moved = base.clone();
        moved.nodes[a].x = 9.;
        assert!(!same(&base, &vars));
        for (local, remote) in [(&vars, &moved), (&moved, &vars)] {
            let merged = merge(&base, local, remote).unwrap();
            assert_eq!(merged.proto_vars, vars.proto_vars);
            assert_eq!(merged.libraries, vars.libraries);
            assert_eq!(merged.nodes[a].x, 9.);
        }
        let mut other = base.clone();
        other.proto_vars.insert("plan".into(), serde_json::json!("free"));
        assert!(merge(&base, &vars, &other).is_err());
    }

    #[test]
    fn components_participate_in_same_and_merge() {
        let pack = crate::pack::editorial_warm();
        let mut base = Scene::default();
        let f = base.add(Node::new("Frame", 0., 0.));
        let s = base.add(Node::new("Square", 500., 0.));
        let mut local = base.clone();
        crate::components::create_from_frame(&mut local, f, Some("Card"), &pack).unwrap();
        assert!(!same(&base, &local));
        let mut remote = base.clone();
        remote.nodes[s].x = 540.;
        let merged = merge(&base, &local, &remote).unwrap();
        assert_eq!(merged.components.len(), 1);
        assert_eq!(merged.nodes[s].x, 540.);
    }
}
