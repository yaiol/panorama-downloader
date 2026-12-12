<p align="center">
  <img src="docs/assets/logo.png" alt="Panorama Downloader" width="110" height="110">
</p>

<h1 align="center">Panorama Downloader</h1>

<div align="center">
  <strong>Find 360° street-level panoramas and save them as finished pictures.</strong><br>
  Draw an area or a road on the map, or paste links, then download each panorama in one piece, look around in it and keep it on a map.
</div>

<br>

<!-- readme:nav -->

<div align="center">
  <a href="../../releases/latest"><img src="https://img.shields.io/github/v/release/yaiol/panorama-downloader?color=5a4fff&label=release&style=flat-square" alt="Release"></a>
  <a href="../../releases"><img src="https://img.shields.io/github/downloads/yaiol/panorama-downloader/total?color=5a4fff&label=downloads&style=flat-square" alt="Downloads"></a>
</div>

<h3 align="center">
  <a href="https://apps.yaiol.com/p/panorama-downloader/">Website</a>
  <span>&nbsp;·&nbsp;</span>
  <a href="#install">Install</a>
  <span>&nbsp;·&nbsp;</span>
  <a href="#what-it-is">Features</a>
  <span>&nbsp;·&nbsp;</span>
  <a href="#documentation">Documentation</a>
  <span>&nbsp;·&nbsp;</span>
  <a href="#build-from-source">Development</a>
</h3>

<!-- /readme:nav -->

---

## Install

<div align="center">

<table align="center">
<tr>
<th align="center">Windows</th>
<th align="center">macOS</th>
<th align="center">Linux</th>
</tr>
<tr>
<td align="center"><a href="../../releases/latest"><img src="https://img.shields.io/badge/Windows-.exe-5a4fff?style=for-the-badge&amp;logo=windows&amp;logoColor=white" alt="Windows"></a></td>
<td align="center"><a href="../../releases/latest"><img src="https://img.shields.io/badge/macOS-.dmg-5a4fff?style=for-the-badge&amp;logo=apple&amp;logoColor=white" alt="macOS"></a></td>
<td align="center"><a href="../../releases/latest"><img src="https://img.shields.io/badge/Linux-.deb%20%7C%20.AppImage-5a4fff?style=for-the-badge&amp;logo=linux&amp;logoColor=white" alt="Linux"></a></td>
</tr>
<tr>
<td align="center">x64 installer</td>
<td align="center">Apple Silicon</td>
<td align="center">deb package or AppImage</td>
</tr>
</table>

</div>

> **Windows note:** SmartScreen may warn on first launch because the app is not code-signed. Click "More info", then "Run anyway".
>
> Windows is the platform the app is developed and tested on. The macOS and Linux packages are built from the same source on release and have not been tested. Signing in to Google is not available on Linux.

---

## What it is

Panorama Downloader takes you from a spot on the map to finished 360° picture files. A panorama here is one picture of everything around a single spot, taken at street level.

There are two ways to fill the download list. Draw an area or a road on the map and let the app find the panoramas there, or copy links and panorama IDs you already have and add them all with one button. Each one is then saved as a single picture in the folder you choose.

Not every panorama can be had: some older ones are no longer served in a form the app reads, and a picture uploaded by a person can only be added from the search results. The service may also limit searches made without a Google account.

Signing in is optional. Once signed in, the account button shows your account's picture. Your Google session stays on your computer and is sent to Google only, with the area search and to fetch that picture.

---

## Features

- **Search the map** - draw an area, a rectangle or a path, straight or along the streets, and get the panoramas found there with their small pictures.
- **Paste many links** - copy a block of text and press +; every panorama link or ID in it joins the list.
- **Full-size downloads** - one stitched picture per panorama, up to 16,384 pixels wide, in JPEG, PNG or WebP, or smaller if you prefer.
- **Tagged for 360°** - a JPEG carries the position, direction, date, copyright and the 360° mark; a separate metadata file is optional.
- **Your file names** - a pattern built from the ID, the position and the date. Existing files are never overwritten.
- **Destinations** - keep several folders, each with its own file names and, if you like, a sub-folder per city, and pick one from a list. Finding the city's name sends the panorama's position to Photon, only for destinations with that option on.
- **360° viewer** - look around before or after downloading, switch between four views including little planet and crystal ball, and save what you see.
- **Cube faces** - cut a saved panorama into six square pictures.
- **Your panoramas on a map** - see saved pictures where they were taken and export those places as GeoJSON.
- **Gentle with the service** - adjustable pauses between downloads, and one failure need not stop the batch.
- **Your language** - the interface is available in 52 languages.

---

## Documentation

| | |
|---|---|
| **User manual** | [Read it online](https://apps.yaiol.com/p/panorama-downloader/help/) |
| **What's new** | [Release notes](https://apps.yaiol.com/p/panorama-downloader/help/releases/) |
| **Product page** | [apps.yaiol.com](https://apps.yaiol.com/p/panorama-downloader/) |

---

## Build from source

Requires the Rust toolchain (stable) and, for the installer, the Dioxus CLI (`cargo install dioxus-cli`).

```bash
cargo run -p panorama-downloader                                # run in development
cargo test --locked                                             # engine and app tests (those that need the network are ignored by default)
cd app && dx bundle --desktop --release --package-types nsis    # Windows installer → release/
```

---

## Architecture

A Cargo workspace of two crates: the **engine** (everything that is not the window - reading links and IDs, the area search, downloading and stitching, the file names, the tags and the cube faces, with no UI dependency) and the **app** (the Dioxus desktop shell, which polls the engine every 200 ms; the engine never calls back into the window).

| Layer | Technology |
|-------|-----------|
| UI | Dioxus 0.7 on the system WebView |
| Maps | MapLibre GL JS with OpenFreeMap tiles (OpenStreetMap data) |
| Place search and city names | Photon (OpenStreetMap data) |
| Street paths | OSRM, on the FOSSGIS routing server |
| 360° viewer | WebGL |
| Pictures | the `image` crate |
| Tags | EXIF and XMP written into the JPEG |
| Interface languages | flat JSON bundles embedded at build time |
| Packaging | `dx bundle` (NSIS, deb, AppImage, dmg) |

<details>
<summary><b>How a search runs</b></summary>

Points are spread over the shape you drew, more or fewer according to the density you choose, and the service is asked about each in turn, with a pause between requests. Every panorama named in the answers is kept once. A search that is stopped, by you or by the service, keeps what it has found.

</details>

<details>
<summary><b>How a download runs</b></summary>

The engine first reads what the service says about a panorama: its size, position and date. If the destination wants a sub-folder per city, the city is then looked up from the position, one request a second at the most; if that lookup fails, so does the panorama, and where there is no city the file goes into the destination folder itself. The picture usually arrives in small tiles, several at a time, which are joined; some uploaded pictures come as a single file. It is then resized if you asked for it, and encoded. Tags are added to a JPEG. The file is written under a temporary name and renamed once complete, so stopping never leaves half a picture under its final name.

</details>

---

## License

Released under the [MIT License](LICENSE).

The map views use [MapLibre GL JS](https://maplibre.org), included under its [BSD 3-Clause licence](app/assets/map/maplibre-gl-LICENSE.txt). Map data © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. The Google logo icons are from the Logos set by [Streamline](https://github.com/webalys-hq/streamline-vectors), under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

Panorama Downloader is not affiliated with or endorsed by Google. The pictures belong to their owners and to the service that hosts them: check its terms before you download or use them.

<div align="center">
  <sub>Panorama Downloader is part of <a href="https://apps.yaiol.com">yaiol Applications</a>.</sub>
</div>
