//! What each writing is called, for the places that know only its name in the
//! library. Holds the titles a filename can't (`memoire_core::titles`).

use std::collections::HashMap;

use gpui::{App, Global};

use crate::library::Library;

#[derive(Default)]
struct Titles(HashMap<String, String>);

impl Global for Titles {}

pub fn follow(library: &Library, cx: &mut App) {
    let titles = library
        .writings
        .iter()
        .filter(|w| w.title() != memoire_core::name::title(&w.name))
        .map(|w| (w.name.clone(), w.title()))
        .collect();
    cx.set_global(Titles(titles));
}

pub fn title_of(name: &str, cx: &App) -> String {
    cx.try_global::<Titles>()
        .and_then(|titles| titles.0.get(name).cloned())
        .unwrap_or_else(|| memoire_core::titles::shown(name, None))
}
