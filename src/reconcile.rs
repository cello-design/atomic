//! Three-way merge of concurrent, disjoint changes. A layer is the unit of editing.
//! A SlotMap can reuse a vacant index, so preserve one side's exact allocation state.
//! When both sides changed the structure differently there is no safe implicit order.
use crate::scene::Scene;

pub fn same(left: &Scene, right: &Scene) -> bool {
    left.project_id == right.project_id
        && left.order == right.order
        && left.media_refs == right.media_refs
        && left.components == right.components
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
