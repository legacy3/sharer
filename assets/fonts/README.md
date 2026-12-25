# Archivo

ShareR bundles four static cuts of [Archivo](https://github.com/Omnibus-Type/Archivo) under
the SIL Open Font License 1.1 in [OFL.txt](OFL.txt). Bundling keeps native text metrics
consistent across machines without contacting a font service.

The cuts are modified: they were instantiated from the variable font that
[Google Fonts](https://github.com/google/fonts/tree/main/ofl/archivo) distributes, with
`fontTools.varLib.instancer`, and reduced to Latin text, punctuation and arrows with
`fontTools.subset`. Everything else comes from the fonts of the operating system.

| File                         | Family            | Weight | Width | Used for                 |
| ---------------------------- | ----------------- | ------ | ----- | ------------------------ |
| `Archivo-Regular.ttf`        | `Archivo`         | 400    | 100 % | Text                     |
| `Archivo-Medium.ttf`         | `Archivo`         | 500    | 100 % | Row titles and buttons   |
| `Archivo-SemiBold.ttf`       | `Archivo`         | 600    | 100 % | Headings and ruler flags |
| `ArchivoFigures-Regular.ttf` | `Archivo Figures` | 480    | 90 %  | Large numerals only      |

The layout features `kern`, `mark`, `mkmk`, `ccmp`, `locl`, `liga`, `tnum`, `lnum`, `case`, and
`calt` are kept.

SHA-256:

```text
0e094a7d3c7c4c25cf1310c4b30014f1dae9332220b1c2c88f4fa996f0b05053  Archivo[wdth,wght].ttf (source, not in this repository)
2be84fcd211028e07010308f390c5970d7a2dbed67860dbad493d44e7032fac2  Archivo-Regular.ttf
b02dc6526dfb0c79194111f9aae711fbaf4a641f0ac66ec3b40cc1f984389dcf  Archivo-Medium.ttf
9873beb810cdd2ab6cac90010a70b2f3caa4917f989b43428576730f7bc45665  Archivo-SemiBold.ttf
63014611af0227728740f09946fa10a0f04fb99abb6add817b1c804d590cbb94  ArchivoFigures-Regular.ttf
108b4e57c9c796d3d38d0428ca7ee39de47ad93187302718d9b2d8864b9b716b  OFL.txt
```
