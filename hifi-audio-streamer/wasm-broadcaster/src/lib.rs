use wasm_bindgen::prelude::*;

mod engine;
mod signaling;
mod webrtc;

#[wasm_bindgen(start)]
pub fn main() {
    console_error_panic_hook::set_once();
}
