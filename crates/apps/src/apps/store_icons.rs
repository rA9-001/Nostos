//! The Microsoft Store's logo for an app, by its Store id, kept in a folder so it is asked for once.
//!
//! For an app that is not installed there is nothing on this PC to draw. The Store's catalogue has
//! the same artwork, and one request answers for every id at once. It carries only the ids and a
//! market; nothing about this PC.
//!
//! Every failure (offline, an id the catalogue does not know, a file that will not write) leaves
//! that app without a logo, which the window draws as its initial. Nothing here is worth an error.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use nostos_core::text::strip_prefix_ignore_case;
use nostos_core::{Cancel, Error, Result};
use nostos_sys::http::{Client, Request};
use serde_json::Value;

use crate::files;

const CATALOGUE: &str = "https://displaycatalog.mp.microsoft.com/v7.0/products?market=US&languages=en-US&bigIds=";

/// How long a kept logo is trusted before it is asked for again.
const KEEP_FOR: Duration = Duration::from_secs(60 * 24 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(20);
const AT_ONCE: usize = 6;

/// The logo file for each id that has one, by the id in capitals, fetching those not already kept.
pub fn fetch(ids: &[String], folder: &str, cancel: &Cancel) -> HashMap<String, String> {
    let mut found = HashMap::new();
    let mut wanted = Vec::new();
    let mut seen = HashSet::new();
    for id in ids.iter().filter(|id| is_id(id)).map(|id| id.to_ascii_uppercase()).filter(|id| seen.insert(id.clone())) {
        let file = file_of(folder, &id);
        let age = std::fs::metadata(&file).and_then(|m| m.modified()).ok().map(|m| m.elapsed().unwrap_or_default());
        match age {
            Some(age) if age < KEEP_FOR => drop(found.insert(id, file)),
            _ => wanted.push(id),
        }
    }
    if wanted.is_empty() {
        return found;
    }

    if std::fs::create_dir_all(folder).is_ok()
        && let Ok(client) = Client::new(TIMEOUT, true)
    {
        let (desktop, apps): (Vec<&String>, Vec<&String>) = wanted.iter().partition(|id| is_desktop(id));
        // The catalogue's one request, and one for each program it does not describe.
        let mut asked: Vec<Vec<&String>> = desktop.into_iter().map(|id| vec![id]).collect();
        if !apps.is_empty() {
            asked.push(apps);
        }
        let answers = Mutex::new(Vec::new());
        in_parallel(asked, &|ids| {
            let answer = if is_desktop(ids[0]) {
                get(&client, &desktop_product(ids[0]), cancel)
                    .map(|json| desktop_logo_url(&text(&json)).map(|url| (ids[0].clone(), url)).into_iter().collect())
            } else {
                let ids: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
                get(&client, &format!("{CATALOGUE}{}", ids.join(",")), cancel).map(|json| logo_urls(&text(&json)))
            };
            answers.lock().unwrap_or_else(|e| e.into_inner()).extend(answer.unwrap_or_default());
        });

        let mut logos = answers.into_inner().unwrap_or_default();
        logos.iter_mut().for_each(|(id, _)| id.make_ascii_uppercase());
        logos.retain(|(id, _)| wanted.contains(id));
        let kept = Mutex::new(&mut found);
        in_parallel(logos, &|(id, url)| {
            let file = file_of(folder, &id);
            if get(&client, &url, cancel).and_then(|bytes| keep(&file, &bytes)).is_ok() {
                kept.lock().unwrap_or_else(|e| e.into_inner()).insert(id, file);
            }
        });
    }

    // Offline, or the catalogue answered with something else: an old logo is better than none.
    for id in wanted {
        let file = file_of(folder, &id);
        if !found.contains_key(&id) && files::file_exists(&file) {
            found.insert(id, file);
        }
    }
    found
}

fn in_parallel<T: Send>(items: Vec<T>, work: &(impl Fn(T) + Sync)) {
    let threads = items.len().min(AT_ONCE);
    let items = Mutex::new(items);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let item = items.lock().unwrap_or_else(|e| e.into_inner()).pop();
                    match item {
                        Some(item) => work(item),
                        None => return,
                    }
                }
            });
        }
    });
}

fn get(client: &Client, url: &str, cancel: &Cancel) -> Result<Vec<u8>> {
    let response = Request::get(url).send_with(client, 0, |_| Ok(()))?;
    if !response.is_success() {
        return Err(Error::other(format!("the server answered {}", response.status)));
    }
    response.bytes(16 * 1024 * 1024, cancel)
}

/// Written beside its place and moved there, so that a half-written logo is never one.
fn keep(file: &str, bytes: &[u8]) -> Result<()> {
    let part = format!("{file}.part");
    std::fs::write(&part, bytes)?;
    Ok(std::fs::rename(&part, file)?)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)).into_owned()
}

fn file_of(folder: &str, id: &str) -> String {
    files::join(folder, &format!("{id}.png"))
}

/// The logo to use for each product in a catalogue answer.
///
/// The images are listed by purpose. "Logo" is the app's icon, at 50 to 300 pixels; the smallest
/// that is still at least 64 is drawn at 28 without going soft. A product without one falls back
/// to a square "Tile", which is the same icon on its tile colour.
pub fn logo_urls(json: &str) -> Vec<(String, String)> {
    let document: Value = serde_json::from_str(json).unwrap_or_default();
    let products = document["Products"].as_array().map(Vec::as_slice).unwrap_or_default();
    products
        .iter()
        .filter_map(|product| {
            let id = product["ProductId"].as_str()?;
            let images = product["LocalizedProperties"][0]["Images"].as_array()?;
            let best = |purpose: &str| {
                let square = images.iter().filter(|i| i["ImagePurpose"] == purpose).filter_map(|i| {
                    let width = i["Width"].as_i64().filter(|&w| w > 0 && i["Height"].as_i64() == Some(w))?;
                    Some((width, i["Uri"].as_str()?))
                });
                // Those large enough first, smallest first; then the rest, largest first.
                square.min_by_key(|&(width, _)| if width >= 64 { (0, width) } else { (1, -width) })
            };
            let (_, uri) = best("Logo").or_else(|| best("Tile"))?;
            let uri = if uri.starts_with("//") { format!("https:{uri}") } else { uri.to_string() };
            Some((id.to_string(), uri))
        })
        .collect()
}

/// A desktop program in the Store, whose id the catalogue does not know: Teams is one.
fn is_desktop(id: &str) -> bool {
    strip_prefix_ignore_case(id, "XP").is_some()
}

/// Where such a program is described. This is the service winget's Store source reads.
fn desktop_product(id: &str) -> String {
    format!(
        "https://storeedgefd.dsx.mp.microsoft.com/v9.0/products/{id}?market=US&locale=en-us&deviceFamily=Windows.Desktop"
    )
}

/// The logo of a desktop program, from the Store's description of it. It comes at full size from
/// an image service that scales on request, so it is asked for at 128 pixels.
pub fn desktop_logo_url(json: &str) -> Option<String> {
    let document: Value = serde_json::from_str(json).ok()?;
    let images = document["Payload"]["Images"].as_array()?;
    let address = images
        .iter()
        .filter(|i| i["ImageType"] == "logo")
        .filter_map(|i| i["Url"].as_str())
        .find(|url| strip_prefix_ignore_case(url, "https://").is_some())?;
    let size = if address.contains("images-eds") { "&w=128&h=128" } else { "" };
    Some(address.replace("format=source", "format=png") + size)
}

/// Letters and digits only, so nothing else ends up in the request or a file name.
fn is_id(id: &str) -> bool {
    (9..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn the_smallest_logo_that_is_large_enough_is_taken_and_a_square_tile_failing_that() {
        let json = r#"{"Products":[
            {"ProductId":"9WZDNCRFHVN5","LocalizedProperties":[{"Images":[
              {"ImagePurpose":"Tile","Width":300,"Height":300,"Uri":"//x/tile"},
              {"ImagePurpose":"Logo","Width":50,"Height":50,"Uri":"//x/50"},
              {"ImagePurpose":"Logo","Width":100,"Height":100,"Uri":"//x/100"},
              {"ImagePurpose":"Logo","Width":75,"Height":75,"Uri":"//x/75"}]}]},
            {"ProductId":"9P1J8S7CCWWT","LocalizedProperties":[{"Images":[
              {"ImagePurpose":"Tile","Width":310,"Height":150,"Uri":"//x/wide"},
              {"ImagePurpose":"Tile","Width":44,"Height":44,"Uri":"//x/44"}]}]},
            {"ProductId":"NOIMAGES","LocalizedProperties":[]}
          ]}"#;
        assert_eq!(
            logo_urls(json),
            [("9WZDNCRFHVN5", "https://x/75"), ("9P1J8S7CCWWT", "https://x/44")].map(|(a, b)| (a.into(), b.into()))
        );
        assert!(logo_urls("<html>").is_empty() && logo_urls("{}").is_empty());
    }

    #[test]
    fn a_desktop_programs_logo_is_asked_for_small() {
        let json = r#"{"Payload":{"Images":[
            {"ImageType":"screenshot","Url":"https://images-eds-ssl.xboxlive.com/image?url=shot&format=source"},
            {"ImageType":"logo","Url":"https://images-eds-ssl.xboxlive.com/image?url=abc&format=source","Width":2160}]}}"#;
        assert_eq!(
            desktop_logo_url(json).as_deref(),
            Some("https://images-eds-ssl.xboxlive.com/image?url=abc&format=png&w=128&h=128")
        );
        assert_eq!(desktop_logo_url(r#"{"Payload":{}}"#), None);
    }

    #[test]
    fn a_logo_already_kept_is_not_asked_for_again_and_a_wrong_id_never() {
        let root = Folder::new();
        let file = root.file("9WZDNCRFHVN5.png", 10);
        let ids = ["9wzdncrfhvn5", "9WZDNCRFHVN5", "../../../x", "short"].map(String::from);
        let found = fetch(&ids, root.root(), &Cancel::new());
        assert_eq!(found, HashMap::from([("9WZDNCRFHVN5".to_string(), file)]));
    }
}
