use wasm_bindgen::prelude::*;

mod engine;
mod webrtc;
mod signaling;

#[wasm_bindgen(start)]
pub fn main() {
    console_error_panic_hook::set_once();
}
