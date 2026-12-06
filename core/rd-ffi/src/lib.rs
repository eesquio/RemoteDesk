//! Ponte entre o núcleo Rust e a interface Flutter.
//! O arquivo `frb_generated.rs` é gerado por `flutter_rust_bridge_codegen`.

pub mod api;
mod attention;
mod frb_generated;
pub mod texture;
mod window;

#[cfg(all(test, windows))]
mod e2e_tests;
