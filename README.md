<p align="center"><img src="logo.svg" width="96" height="96" alt="foundry-qr"></p>

<h1 align="center">foundry-qr</h1>

<p align="center">From-scratch <b>QR Code</b> encoder (GF(256) + Reed-Solomon) in pure, zero-dependency Rust — also compiles to WebAssembly.</p>

<p align="center">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-blue">
  <img alt="Dependencies" src="https://img.shields.io/badge/dependencies-0-brightgreen">
  <img alt="Rust" src="https://img.shields.io/badge/rust-stable-orange">
  <img alt="WASM" src="https://img.shields.io/badge/wasm-ready-654ff0">
  <img alt="Tests" src="https://img.shields.io/badge/tests-passing-success">
</p>



---

Part of the **Foundry Tools** engines: the algorithm behind the in-browser QR tool, as a real,
tested Rust crate. Built from ISO/IEC 18004 — GF(256) arithmetic, Reed-Solomon error correction,
byte mode, **versions 1–10**, all **8 data masks** with penalty scoring, BCH format/version info.
`#![forbid(unsafe_code)]`.

## Use it (Rust)
```rust
let qr = foundry_qr::generate("https://tools.rossward.dev", 'M').unwrap();
println!("{}x{}, version {}, mask {}", qr.size, qr.size, qr.version, qr.mask);
for row in &qr.modules {
    println!("{}", row.iter().map(|&d| if d { '█' } else { ' ' }).collect::<String>());
}
```

## Use it (WebAssembly)
```bash
wasm-pack build --target web --release
```
```js
import init, { qr_modules, qr_size } from "./pkg/foundry_qr.js";
await init();
const n = qr_size("hello", "M");
const flat = qr_modules("hello", "M"); // row-major 0/1, length n*n
```

## Test
```bash
cargo test
```
Verified vs ISO/IEC 18004: GF exp/log inverse · EC-block totals equal the published per-version
codeword totals · **Reed-Solomon codewords have zero syndromes** · BCH format strings
(M/mask0 = `0b101010000010010`) and version info (v7 `0x07C94` … v10 `0x0A4D3`) · end-to-end
structure (size, finder patterns, timing).

## License
MIT © Ross Ward
