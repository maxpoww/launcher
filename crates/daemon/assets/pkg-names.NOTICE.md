# The apps' names table — whose words these are

`pkg-names.tsv` holds, for 1270 apps of nixpkgs, **the app's own name and its
search keywords** in English and in the languages the shell speaks. The dock
did not write any of them. Each app's authors and translators did, in the
app's MetaInfo file and its desktop file; two public catalogues gather them,
and the table is a selection from those two:

| Catalogue | Where | Apps taken |
|---|---|---|
| Flathub's AppStream catalogue | `https://dl.flathub.org/repo/appstream/x86_64/appstream.xml.gz` | 761 |
| Debian's DEP-11 components (trixie, main) | `https://deb.debian.org/debian/dists/trixie/main/dep11/Components-amd64.yml.gz` | 509 |

`pkg-names.sources.tsv`, beside this file, says for every app which catalogue
it came from, the component's id there, Debian's package, and whether the app
has a MetaInfo file of its own. The table is made by `tools/pkg-names/`
(`gen-pkg-names.sh`); nothing in it is edited by hand, and the dock reads it
from its own binary — it fetches nothing.

## The terms

**The words stay their authors' and translators'.** They are not under the
dock's licence, and gathering them here changes nothing about them.

**An app with a MetaInfo file** (1005 of the 1270: all of Flathub's, 244 of
Debian's). AppStream has each MetaInfo file name the licence of the metadata
itself (`<metadata_license>`), and takes only licences reviewed "to allow the
metainfo metadata to be combined with arbitrary other data in one file":

    FSFAP  MIT  0BSD  CC0-1.0  CC-BY-3.0  CC-BY-4.0  CC-BY-SA-3.0  CC-BY-SA-4.0
    GFDL-1.1  GFDL-1.2  GFDL-1.3  BSL-1.0  FTL  FSFUL

(<https://www.freedesktop.org/software/appstream/docs/chap-Metadata.html>,
`<metadata_license/>`.) Flathub requires the tag of every app, and the
composer both catalogues are made with leaves out a MetaInfo file under any
other licence (its error `metainfo-license-invalid`: "We only support a
limited set of licenses that went through legal review").

Every one of these licences allows copying and redistribution. Some ask for
credit and for the licence to be named: the sources file names each app and
the catalogue that publishes its metadata, and this file the licences it can
be under. CC-BY-SA and GFDL ask that a changed version stay under the same
terms: the table selects and copies — keywords are put in lower case and a
repeated one left out; no name or keyword is rewritten.

**Which of the fourteen an app chose is not in either catalogue** — both leave
the tag out of what they publish (checked 2026-12-16, and Fedora's catalogue
too). It is in the app's own MetaInfo file, `share/metainfo/<id>.metainfo.xml`
of its package. In the files on the machine this table was made on, most say
CC0-1.0, then FSFAP and MIT.

**An app with only a desktop file** (265, all from Debian, marked
`desktop-file` in the sources file). Debian's generator makes a component from
the program's desktop file when it has no MetaInfo. Those names and keywords
are part of the program, under the program's own licence — free software, as
everything in Debian's `main` is; the package's `copyright` file names it
(`https://metadata.ftp-master.debian.org/changelogs/main/`, by package).

**The program's licence**, where a catalogue gives it, is the last column of
the sources file. It is the licence of the PROGRAM, not of these words.

## If one of these is yours

An entry that should be credited differently, corrected or left out: say so in
the dock's repository and it is done at the next regeneration.
