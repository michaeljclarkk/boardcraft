# Attribution

Every non-code asset in this repository, and every third-party asset embedded by its default
application builds, is listed here with its author, source and license. Boardcraft's own code
and original assets are MIT OR Apache-2.0 (see [LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE) and [NOTICE](NOTICE)).

## Bundled in the repository

| Asset | Author | Source | License |
|---|---|---|---|
| `crates/boardcraft-ui/assets/fonts/Figtree-{Regular,Medium,SemiBold,Bold,Italic,BoldItalic}.ttf` | The Figtree Project Authors (Erik Kennedy) | [erikdkennedy/figtree](https://github.com/erikdkennedy/figtree) | OFL-1.1 (`crates/boardcraft-ui/assets/fonts/Figtree-OFL.txt`) |
| `crates/boardcraft-ui/assets/fonts/FiraMono-Medium.ttf` | The Mozilla Foundation and Telefonica S.A.; Carrois Corporate & Edenspiekermann AG | [mozilla/Fira](https://github.com/mozilla/Fira) | OFL-1.1 (`crates/boardcraft-ui/assets/fonts/FiraMono-LICENSE.txt`) |
| `crates/boardcraft-ui/assets/fonts/OpenSans-{Regular,Semibold,Italic,Bold,BoldItalic}.ttf` | Google Corporation; Ascender Corporation | [googlefonts/opensans](https://github.com/googlefonts/opensans) | Apache-2.0 (`crates/boardcraft-ui/assets/fonts/OpenSans-LICENSE.txt`) |
| `crates/web/fonts/IBMPlexSans-Regular.ttf` | IBM Corp.; Bold Monday | [IBM/plex](https://github.com/IBM/plex) | OFL-1.1, Reserved Font Name "Plex" (`crates/web/fonts/LICENSE.txt`) |
| `crates/boardcraft-ui/assets/maps/world-z0-6.pmtiles` | OpenStreetMap contributors; Natural Earth; Protomaps schema | [OpenStreetMap copyright](https://www.openstreetmap.org/copyright), [Natural Earth](https://www.naturalearthdata.com/), [aegea-dev/videre basemap release](https://github.com/aegea-dev/videre/releases/tag/basemap-v1) | ODbL-1.0 for OpenStreetMap data; Natural Earth is public domain (`crates/boardcraft-ui/assets/maps/ATTRIBUTION.txt`, `crates/boardcraft-ui/assets/maps/ODbL-1.0.txt`) |
| `crates/boardcraft-ui/assets/files_empty.svg` | Boardcraft contributors | original artwork for this repository | MIT OR Apache-2.0 |
| `crates/desktop/assets/boardcraft-icon.res`, `crates/web/assets/boardcraft-icon.png`, `crates/boardcraft-ui/assets/boardcraft-icon.png`, `android/res/mipmap-*/boardcraft.png` | Boardcraft contributors | original Boardcraft beaver app icon for this repository | MIT OR Apache-2.0 |
| `crates/boardcraft-ui/src/groups/files/text/native-json-escapes.bin` | Boardcraft contributors | generated table of per-scalar escaping results observed from the .NET `System.Text.Encodings.Web` encoder; no third-party source copied | MIT OR Apache-2.0 |
| `crates/boardcraft-ui/tests/fixtures/{archive-sample.zip,audio-sample.wav,avif-sample.avif,sheet-sample.xlsx,video-sample.mp4,word-sample.docx}` | Boardcraft contributors | original synthetic test fixtures for this repository; no third-party content | MIT OR Apache-2.0 |

The OpenStreetMap-derived basemap is unmodified. Its license and attribution are also shown in
the map UI; the archive's source, size and SHA-256 are recorded in
`crates/boardcraft-ui/assets/maps/ATTRIBUTION.txt`.

The documentation screenshots and architecture diagram in `docs/images/` and Windows version resources (`*-version.rc` and `*-version.res`) are Boardcraft contributions under MIT OR Apache-2.0.

## Embedded by dependencies

These assets are not checked into this repository, but Boardcraft's builds embed them through
the pinned dependencies listed.

| Asset | Author | Source | License |
|---|---|---|---|
| gpui-kit-assets 0.11.0 default icons (`assets/icons/*.svg`) | Lucide Icons and Contributors; Feather-derived icons by Cole Bemis | [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit), [lucide-icons/lucide](https://github.com/lucide-icons/lucide) | ISC; Feather-derived icons MIT (full text in `NOTICE`) |
| Android emoji fallback `NotoColorEmoji.ttf` from gpui-mobile's example assets | Google LLC / The Noto Project Authors | [googlefonts/noto-emoji](https://github.com/googlefonts/noto-emoji), via [longbridge/gpui-mobile at 7548ebc4](https://github.com/longbridge/gpui-mobile/tree/7548ebc4b24f00494af9976af8852c7163ded9ce/example/android/gradle/app/src/main/assets/fonts) | OFL-1.1 (`android/res/raw/noto_color_emoji_license.txt`) |
| hayro-interpret 0.7.0 standard-14 fonts (`assets/Foxit*.pfb`) | Foxit Software Inc. / PDFium Authors | [storytold/craft-libs at 9888a585](https://github.com/storytold/craft-libs/tree/9888a585552d872ec94734daf064f96a0a25c41e/vendor/hayro-interpret/assets) | [BSD-3-Clause](https://github.com/storytold/craft-libs/blob/9888a585552d872ec94734daf064f96a0a25c41e/vendor/hayro-interpret/assets/LICENSE_FOXIT) |
| hayro-interpret 0.7.0 default CMYK profile (`assets/CGATS001Compat-v2-micro.icc`) | Clinton Ingram (Compact ICC Profiles) | [saucecontrol/Compact-ICC-Profiles](https://github.com/saucecontrol/Compact-ICC-Profiles), via craft-libs at the commit above | [CC0-1.0](https://github.com/storytold/craft-libs/blob/9888a585552d872ec94734daf064f96a0a25c41e/vendor/hayro-interpret/assets/CGATS_LICENSE.txt) |
| hayro-cmap 0.1.0 character-code maps (`assets/cmaps.brotli`) | Adobe | [storytold/craft-libs at 9888a585](https://github.com/storytold/craft-libs/tree/9888a585552d872ec94734daf064f96a0a25c41e/vendor/hayro-cmap/assets) | [BSD-3-Clause](https://github.com/storytold/craft-libs/blob/9888a585552d872ec94734daf064f96a0a25c41e/vendor/hayro-cmap/assets/LICENSE.txt) |

Original assets are covered by the repository license. Third-party code and the notices that
accompany it are listed in [NOTICE](NOTICE); license files for bundled assets are kept beside
those assets.
