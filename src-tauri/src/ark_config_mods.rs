use crate::models::ModItem;

pub(crate) fn active_mod_ids(map_code: &str, mods: &[ModItem]) -> Vec<String> {
    let required = crate::server_maps::MAPS
        .iter()
        .find(|map| map.code == map_code)
        .and_then(|map| map.required_mod.as_deref());
    required
        .into_iter()
        .map(str::to_owned)
        .chain(
            mods.iter()
                .filter(|item| item.enabled)
                .map(|item| item.id.trim().to_string())
                .filter(|id| !id.is_empty() && Some(id.as_str()) != required),
        )
        .collect()
}
