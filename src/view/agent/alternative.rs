use super::*;

pub(in crate::view) fn replace(e: &mut editor::Editor, copy: Id) -> Result<String, String> {
    let scene = &e.scene;
    let ids = scene.scope(&[copy]);
    let mut pairs = Vec::new();
    let mut originals = HashSet::new();
    let by_uid: std::collections::HashMap<_, _> = scene
        .order
        .iter()
        .filter_map(|&i| scene.nodes[i].uid.as_deref().map(|uid| (uid, i)))
        .collect();
    for &id in &ids {
        let source = scene.nodes[id]
            .alternative_of
            .as_deref()
            .and_then(|uid| by_uid.get(uid))
            .copied()
            .ok_or("Original or copy changed structure. Both were kept.")?;
        if !originals.insert(source) || e.is_locked(source) || e.is_locked(id) {
            return Err("Cannot replace locked or ambiguous layers".into());
        }
        pairs.push((id, source));
    }
    let root = pairs
        .iter()
        .find(|(id, _)| *id == copy)
        .ok_or("Select an alternative")?
        .1;
    if scene.nodes[root].parent.is_some()
        || scene.nodes[copy].parent.is_some()
        || ids.iter().any(|id| originals.contains(id))
        || scene.scope(&[root]).into_iter().collect::<HashSet<_>>() != originals
    {
        return Err("Original or copy changed structure. Both were kept.".into());
    }
    let dx = scene.nodes[root].x - scene.nodes[copy].x;
    let dy = scene.nodes[root].y - scene.nodes[copy].y;
    let mut next = scene.clone();
    for (id, source) in pairs {
        let before = &scene.nodes[source];
        let mut node = scene.nodes[id].clone();
        if node.is_frame() != before.is_frame()
            || node
                .parent
                .and_then(|p| scene.nodes[p].alternative_of.as_ref())
                != before.parent.and_then(|p| scene.nodes[p].uid.as_ref())
        {
            return Err("Layer hierarchy changed. Both were kept.".into());
        }
        node.x += dx;
        node.y += dy;
        node.uid = before.uid.clone();
        node.alternative_of = before.alternative_of.clone();
        node.parent = before.parent;
        node.groups = before.groups.clone();
        node.taste_pins = before.taste_pins.clone();
        node.frame_title = before.frame_title.clone();
        next.nodes[source] = node;
        next.nodes.remove(id);
    }
    next.order.retain(|id| next.nodes.contains_key(*id));
    next.validate()?;
    e.commit_scene(next)?;
    e.select_ids(vec![root]);
    Ok("Original replaced. Undo to restore both.".into())
}
