//! A proposed variation is ordinary artwork. Only an explicit replacement touches its source.
use crate::scene::Id;
use crate::scene::Scene;

pub(crate) fn beside(
    original: &Scene,
    mut proposal: Scene,
    targets: &[Id],
) -> Result<(Scene, Vec<Id>, Vec<Id>), String> {
    if proposal.order != original.order {
        return Err("Structural change needs a separate branch".into());
    }
    original.validate()?;
    let mut roots = Vec::new();
    for &target in targets {
        if !original.nodes.contains_key(target) {
            return Err("Missing original".into());
        }
        let mut root = target;
        while let Some(parent) = original.nodes[root].parent {
            root = parent;
        }
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let scope = original.scope(&roots);
    if scope.iter().any(|&i| original.nodes[i].uid.is_none()) {
        return Err("Save the original before making a variation".into());
    }
    let copies = proposal.duplicate(&scope);
    if copies.len() != scope.len() || copies.is_empty() {
        return Err("Could not copy selection".into());
    }
    let map: std::collections::HashMap<_, _> =
        scope.iter().copied().zip(copies.iter().copied()).collect();
    let edge = original
        .order
        .iter()
        .map(|&i| original.nodes[i].bounds().x1)
        .fold(f64::NEG_INFINITY, f64::max);
    let left = copies
        .iter()
        .map(|&i| proposal.nodes[i].bounds().x0)
        .fold(f64::INFINITY, f64::min);
    for (&src, &dst) in &map {
        let parent = original.nodes[src].parent.map(|id| map[&id]);
        let node = &mut proposal.nodes[dst];
        node.parent = parent;
        node.x += edge + 48. - left;
        node.alternative_of = original.nodes[src].uid.clone();
        node.taste_pins = Default::default();
    }
    // Restore even siblings that layout may have touched while forming the candidate.
    for &id in &original.order {
        if original.nodes[id] != proposal.nodes[id] {
            proposal.nodes[id] = original.nodes[id].clone();
        }
    }
    let selected = roots.iter().map(|id| map[id]).collect();
    proposal.validate()?;
    Ok((proposal, copies, selected))
}
