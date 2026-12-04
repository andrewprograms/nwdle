# nwdle

A Rust app for untangling proprietary navisworks NWD format.

## Purpose

The purpose of this app is to extract the geometry, collection names, and textures from Navisworks `.NWD` files and export them to open source 3d formats such as `.GLB`.

NWD files are so ubiquitous in the engineering industry but they don't work in any open software. I've banged my head against the wall from so many NWD models that I wished I could open and improve in Blender, so this repo serves to make NWD files accessible for that specific purpose.

## CLI usage

This command extracts `model.nwd` into a new directory named `extracted`.

```sh
nwdle -e model.nwd -o extracted
```

The long form is `nwdle --extract model.nwd --output extracted`. The original `nwdle extract model.nwd --out extracted` also works. Run `nwdle -h` or `nwdle --help` to list all commands and options. Use `nwdle -V` or `nwdle --version` to print the program version.

## Test files

The included NWD test files are provided by [Innerscene](https://www.innerscene.com/) under CC0. Thanks to them for making these models freely available.
