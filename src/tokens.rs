//! A bounded DTCG import for the palette, including alias chains and Kit role names.
use crate::pack::{Palette, parse_hex, to_hex};
use serde_json::Value;
use std::collections::HashSet;

fn resolve<'a>(root: &'a Value, mut token: &'a Value) -> Result<&'a Value, String> {
    let mut seen = HashSet::new();
    loop {
        let value = token.get("$value").unwrap_or(token);
        let Some(alias) = value
            .as_str()
            .and_then(|s| s.strip_prefix('{'))
            .and_then(|s| s.strip_suffix('}'))
        else {
            return Ok(value);
        };
        if !seen.insert(alias) || seen.len() > 64 {
            return Err(format!("Alias cycle or excessive depth at {alias}"));
        }
        token = alias
            .split('.')
            .try_fold(root, |node, key| node.get(key))
            .ok_or_else(|| format!("Unknown token {alias}"))?;
    }
}
fn color(v: &Value) -> Result<String, String> {
    if let Some(raw) = v.as_str() {
        return parse_hex(raw)
            .map(to_hex)
            .ok_or("Expected an opaque sRGB color".into());
    }
    if v["colorSpace"] != "srgb" || v.get("alpha").is_some_and(|a| a.as_f64() != Some(1.)) {
        return Err("Only opaque sRGB colors can be bound to palette roles".into());
    }
    let components = v["components"]
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or("Expected three sRGB components")?;
    let mut rgb = [0; 3];
    for (c, x) in rgb.iter_mut().zip(components) {
        let value = x
            .as_f64()
            .filter(|x| (0.0..=1.0).contains(x))
            .ok_or("Component outside 0–1")?;
        *c = (value * 255.).round() as u8;
    }
    Ok(to_hex(rgb))
}
pub fn import(src: &str, base: &Palette) -> Result<Palette, String> {
    let root: Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
    let mut out = base.clone();
    let mut count = 0;
    for (role, kit) in [
        ("accent", "action-primary"),
        ("surface", "surface-raised"),
        ("ink", "text-primary"),
        ("bg", "surface-canvas"),
        ("border", "border-default"),
        ("danger", "status-danger"),
        ("on_accent", "text-on-action"),
        ("muted", "text-muted"),
    ] {
        let Some(v) = root["component"]["mark"]
            .get(role)
            .or_else(|| root["semantic"].get(kit))
            .or_else(|| root["semantic"].get(role))
            .or_else(|| root["palette"].get(role))
            .or_else(|| root.get(role))
        else {
            continue;
        };
        let val = color(resolve(&root, v)?)?;
        *out.get_mut(role).unwrap() = val;
        count += 1;
    }
    if count == 0 {
        return Err("No matching palette or Kit roles found".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_roundtrip_and_alias_cycle() {
        let p = crate::pack::editorial_warm();
        let src = crate::output::tokens(&p).unwrap();
        let other = crate::pack::studio_slate();
        assert_eq!(
            import(std::str::from_utf8(&src).unwrap(), &other.palette).unwrap(),
            p.palette
        );
        assert!(
            import(
                r#"{"accent":{"$value":"{base}"},"base":{"$value":"{accent}"}}"#,
                &p.palette
            )
            .is_err()
        );
    }
}
