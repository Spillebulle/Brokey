# Building Brokey from source

```sh
git clone https://github.com/Spillebulle/Brokey && cd Brokey
npm ci                        # the page
cargo build --release         # brokey, brokey-helper
cargo run -p brokey -- search steam     # the text mode, no window needed
npm run app:dev               # the window, needs webkit2gtk-4.1 and its headers
```

How the sources, the grouping and the helper fit together is in
[`architecture.md`](architecture.md).
