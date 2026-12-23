//! The plugin marketplace (`market.*`): what the known marketplaces offer, installing a plugin from one,
//! and adding or removing a marketplace by its address.
//!
//! Installing downloads and checks a package (see `khonsu_core::marketplace`) and runs nothing of it. The
//! plugin then goes through the same approval as one installed from a folder, before its form opens.

use khonsu_core::marketplace;
use serde_json::{json, Value as Json};

use crate::sources::plugin_json;
use crate::{arg, unknown, Reply};

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // → {marketplaces: [{name, location}], listings, unreachable: [{marketplace, location, message}],
        // error?}: every marketplace's index, which is the network. A listing is its entry (`id, name,
        // version, description, permissions`) with `marketplace`, the `target` of the package for this
        // computer (null: none), the version `installed` (null: not), and whether that is out of date.
        "market.load" => {
            let marketplaces = marketplace::list();
            Ok(match marketplace::available(None, None) {
                Ok((listings, unreachable)) => json!({"marketplaces": marketplaces, "listings": listings, "unreachable": unreachable}),
                Err(e) => json!({"marketplaces": marketplaces, "listings": [], "unreachable": [], "error": e.to_string()}),
            })
        }
        // {spec: "<id>@<marketplace>"} → plugin: downloads, checks and installs one listing.
        "market.install" => {
            let installed = marketplace::install(&arg::<String>(args, "spec")?).map_err(|e| e.to_string())?;
            Ok(plugin_json(&installed.plugin))
        }
        // {location} → {name, plugins}: adds the marketplace at an `owner/repo`, an https address or a
        // folder; `plugins` is how many it lists.
        "market.add" => {
            let (added, index) = marketplace::add(&arg::<String>(args, "location")?, None).map_err(|e| e.to_string())?;
            Ok(json!({"name": added.name, "plugins": index.plugins.len()}))
        }
        // {name}: forgets a marketplace. What was installed from it stays.
        "market.remove" => marketplace::remove(&arg::<String>(args, "name")?).map(|_| Json::Null).map_err(|e| e.to_string()),
        _ => unknown(method),
    }
}
