# Prism Engine 1.2

Runs the game for Prism Launcher. Private build, tuned for one PC: RTX 5060 8 GB, Ryzen 5 7600X3D,
16 GB of memory, 1920x1080.

## Build

Close the game first: the link step needs most of the memory.

    cargo build --release -p prism

Then copy `target\release\prism.exe` to `Prism Engine\bin\`.

- `crates/prism-gpu/src/kept.rs` has the names and digests that keep the shader cache on disk good.
- `docs/environment-variables.md` lists the switches. The old names (`LARP_...`) still work.

## Where it comes from

Prism Engine is a changed and renamed version of other people's work, under **GPL-3.0-or-later**
([LICENSE](LICENSE)). The git history names every author.

- [larp](https://github.com/larpcity/larp) and its contributors, through
  [larp-amd](https://github.com/iceboerg00/larp-amd), tag amd-4.6: the base
- [VIctory](https://github.com/Marvisak/VIctory) by Marvisak and contributors (GPL-3.0-or-later)
- [Darner](https://github.com/tyr0nsur/Darner) and contributors (GPL-3.0-or-later): controller, prompts, HDR and more
- [jaxe](https://github.com/MrEikka/jaxe) by MrEikka: parts of the performance panel and frame generation
- [XCL](https://github.com/ivall/xcl) by ivall and contributors (GPL-2.0-only): behavioral reference

Whoever gets a copy of the program has to be able to get this source too (GPL).
