# gen-pkg-names.sh's worker: Flathub's AppStream catalogue + Debian's DEP-11
# + a nixpkgs index (one with desktop-file stems: the flake's package index)
# -> crates/daemon/assets/pkg-names.tsv
#
# Each nixpkgs package that ships a .desktop file is matched to the AppStream
# component that launches the SAME desktop file (a component's launchable
# desktop-id, or its id), so a name is never borrowed from another program.
# Kept per package: its name and search keywords in English and in each
# language the shell ships, as the app's own translators wrote them (its
# .desktop file and metainfo) — what the installed app is called in the grid.
#
#   attr <TAB> lang <TAB> name <TAB> keyword;keyword;…
#
# WHERE EACH APP'S WORDS CAME FROM is written beside the table
# (pkg-names.sources.tsv: the catalogue, the component, Debian's package, and
# whether the app has a MetaInfo file of its own or only its desktop file):
# the words are their authors' and translators', under each app's own terms —
# pkg-names.NOTICE.md says which. Neither catalogue carries the licence of an
# app's metadata, so the table cannot name it app by app; the sources file is
# how anyone finds it.
#
#   attr <TAB> source <TAB> component <TAB> package <TAB> from <TAB> project licence
#
# lang is the shell's catalogue tag (en, es, fr, de, it, pt = Brazil,
# pt_PT = Portugal). A language's name left empty is the English one; its
# keywords are its own (English's are searched in every language anyway).
import gzip, os, re, sys, time
import xml.etree.ElementTree as ET

flathub_gz, debian_gz, index_path, out_path = sys.argv[1:5]
aliases_path = sys.argv[5] if len(sys.argv) > 5 else None

# AppStream's language tags -> the shell's catalogue tags.
LANGS = {"": "en", "c": "en", "es": "es", "fr": "fr", "de": "de", "it": "it", "pt-br": "pt", "pt": "pt_PT", "pt-pt": "pt_PT"}
ORDER = ["en", "es", "fr", "de", "it", "pt", "pt_PT"]


def lang_of(tag):
    return LANGS.get((tag or "").replace("_", "-").lower())


def clean(s):
    # One line, no tabs, no field separators of ours.
    return re.sub(r"\s+", " ", (s or "").replace(";", ",")).strip()


def stem(desktop_id):
    return desktop_id[: -len(".desktop")] if desktop_id.endswith(".desktop") else desktop_id


class Comp:
    def __init__(self):
        self.ids = []  # desktop-id stems it launches (and its own id)
        self.kind = ""
        self.names = {}  # lang -> name
        self.keywords = {}  # lang -> [keyword]
        # Where it came from (pkg-names.sources.tsv).
        self.src = ""  # flathub | debian-dep11
        self.cid = ""  # the component's id, as its catalogue writes it
        self.pkg = ""  # Debian's package
        self.metainfo = True  # False: made from the desktop file alone
        self.project_license = ""  # the PROGRAM's licence, where the catalogue says it


# --- Flathub: AppStream XML -------------------------------------------------
XML_LANG = "{http://www.w3.org/XML/1998/namespace}lang"
flathub = []
with gzip.open(flathub_gz, "rb") as f:
    for _, el in ET.iterparse(f, events=("end",)):
        if el.tag != "component":
            continue
        c = Comp()
        c.kind = el.get("type", "")
        cid = (el.findtext("id") or "").strip()
        c.src, c.cid = "flathub", cid
        c.project_license = clean(el.findtext("project_license"))
        if cid:
            c.ids.append(stem(cid))
        for l in el.findall("launchable"):
            if l.get("type") == "desktop-id" and (l.text or "").strip():
                c.ids.append(stem(l.text.strip()))
        for n in el.findall("name"):  # (its own, not its developer's)
            lang = lang_of(n.get(XML_LANG))
            if lang and (n.text or "").strip():
                c.names.setdefault(lang, clean(n.text))
        for ks in el.findall("keywords"):
            lang = lang_of(ks.get(XML_LANG))
            if lang:
                words = [clean(k.text) for k in ks.findall("keyword") if (k.text or "").strip()]
                c.keywords.setdefault(lang, []).extend(w for w in words if w)
        flathub.append(c)
        el.clear()


# --- Debian: DEP-11 YAML (read by hand: only what is needed) ----------------
def scalar(raw):
    raw = raw.strip()
    # (A folded block's indicator, its text joined onto its line.)
    for mark in (">- ", ">+ ", "> ", "|- ", "|+ ", "| "):
        if raw.startswith(mark):
            raw = raw[len(mark):].strip()
            break
    if raw.startswith("'") and raw.endswith("'") and len(raw) >= 2:
        return raw[1:-1].replace("''", "'")
    if raw.startswith('"') and raw.endswith('"') and len(raw) >= 2:
        body = raw[1:-1]
        try:
            return body.encode("latin-1", "backslashreplace").decode("unicode_escape")
        except Exception:
            return body
    return raw


def debian_components(path):
    with gzip.open(path, "rt", encoding="utf-8") as f:
        doc = []
        for line in f:
            line = line.rstrip("\n")
            if line == "---":
                if doc:
                    yield doc
                doc = []
            else:
                doc.append(line)
        if doc:
            yield doc


def joined(lines):
    """A document's lines with each folded scalar's continuation joined to
    the line it continues (a line deeper than any key or item there is)."""
    out = []
    for line in lines:
        if line.startswith("    ") and out and not line.strip().startswith("- "):
            out[-1] = out[-1] + " " + line.strip()
        else:
            out.append(line)
    return out


# What only an app's MetaInfo file can say. Debian's generator also makes a
# component from a desktop file alone (its hint `no-metainfo`): name, summary,
# keywords and categories then come from that file, which carries the
# program's own licence, not a metadata licence.
METAINFO_ONLY = {"ProjectLicense", "Releases", "ContentRating", "Url", "Screenshots", "Developer", "Languages"}

debian = []
for doc in debian_components(debian_gz):
    c = Comp()
    c.src = "debian-dep11"
    section, sub = None, None
    keys = set()
    for line in joined(doc):
        if not line.startswith(" "):
            key, _, rest = line.partition(":")
            section, sub = key, None
            keys.add(key)
            rest = rest.strip()
            if key == "ID":
                c.cid = scalar(rest)
                c.ids.append(stem(c.cid))
            elif key == "Type":
                c.kind = rest
            elif key == "Package":
                c.pkg = clean(scalar(rest))
            elif key == "ProjectLicense":
                c.project_license = clean(scalar(rest))
            continue
        body = line[2:]
        if section == "Name" and not body.startswith("- "):
            lang, _, value = body.partition(":")
            lang = lang_of(lang)
            if lang and value.strip() and value.strip() not in (">-", "|", ">", "|-"):
                c.names.setdefault(lang, clean(scalar(value)))
        elif section == "Keywords":
            if body.startswith("- "):
                if sub:
                    w = clean(scalar(body[2:]))
                    if w:
                        c.keywords.setdefault(sub, []).append(w)
            else:
                sub = lang_of(body.rstrip(":").strip())
        elif section == "Launchable":
            if body.startswith("- ") and sub == "desktop-id":
                c.ids.append(stem(scalar(body[2:])))
            elif not body.startswith("- "):
                sub = body.rstrip(":").strip()
    c.metainfo = bool(keys & METAINFO_ONLY)
    if c.ids:
        debian.append(c)

# Flathub first (the newer translations), Debian where Flathub has none.
by_id = {}
for c in flathub + debian:
    if c.kind not in ("desktop-application", "desktop", "console-application"):
        continue
    for i in c.ids:
        by_id.setdefault(i, c)

# --- the index: attr, pname, desktop stems -----------------------------------
def plain(s):
    return re.sub(r"[^a-z0-9]", "", s.lower())


# A desktop file of a suite's own family: its name without the family's word.
FAMILIES = ("gnome-", "kde-", "xfce4-", "xfce-", "mate-", "lxqt-", "cinnamon-")


def names_the_package(desktop, attr, pname):
    """Whether `desktop` (a stem) is the package's OWN app, not a helper or a
    demo it also ships: named as the package (`thunar`), or so in its last
    reverse-DNS part (`org.gnome.Calculator` for gnome-calculator; the one
    before a bare `Application`: `org.gnome.seahorse.Application`)."""
    tail = attr.split(".", 1)[1] if attr.startswith("kdePackages.") else attr
    own = set()
    for n in (attr, tail, pname):
        own.add(plain(n))
        for family in FAMILIES:
            if n.lower().startswith(family):
                own.add(plain(n[len(family):]))
    own.discard("")
    parts = desktop.split(".")
    last = parts[-1]
    if last.lower() in ("application", "app", "desktop") and len(parts) > 1:
        last = parts[-2]
    return plain(desktop) in own or plain(last) in own


# What a description or a name calls a part of other programs (the Install
# row's `is_part` words): a toolkit's one desktop file is its designer
# (fltk's FLUID), a plugin's its own viewer — neither is what it is.
PARTS = {
    "library", "libraries", "bindings", "binding", "plugin", "plugins", "extension", "extensions", "headers", "driver",
    "drivers", "module", "modules", "theme", "component", "components", "connector", "integration", "codec", "codecs",
    "framework", "thumbnailer", "toolkit",
}


def part_of_others(pname, description):
    words = re.split(r"[^a-z0-9]+", (pname + " " + description).lower())
    return any(w in PARTS for w in words)


# The well-known apps no desktop file finds (aliases.tsv): attr -> component id.
aliases = {}
if aliases_path:
    for line in open(aliases_path, encoding="utf-8"):
        if line.startswith("#") or not line.strip():
            continue
        attr, cid = line.rstrip("\n").split("\t")[:2]
        aliases[attr] = stem(cid)

rows = []
sources = []
matched = 0
single = []
aliased = set()
with open(index_path, encoding="utf-8") as f:
    header = f.readline()
    for line in f:
        cols = line.rstrip("\n").split("\t")
        if len(cols) < 3:
            continue
        attr, pname = cols[0], cols[2]
        stems = [s for s in cols[3].split(";") if s] if len(cols) > 3 else []
        if attr in aliases:
            # (A curated claim: that app, whatever the package ships.)
            comp = by_id.get(aliases[attr])
            if comp is None:
                print(f"   alias {attr} -> {aliases[attr]}: no such app in the catalogues", file=sys.stderr)
                continue
            aliased.add(attr)
        elif not stems:
            continue
        # A library's demos and viewers are not what it is (gtk4's "GTK Demo",
        # libvlc carrying vlc's files): libraries go nameless, as the Install
        # row's `is_part` treats them.
        elif pname.lower().startswith("lib") and not pname.lower().startswith("libre"):
            continue
        else:
            # The desktop file that IS the package (nautilus, not its autorun
            # helper; gnome-shell's Extensions app is not gnome-shell); a
            # package with ONE desktop file is that app whatever it is called
            # (aisleriot's "sol").
            own = [s for s in stems if s in by_id and names_the_package(s, attr, pname)]
            if own:
                comp = by_id[own[0]]
            elif len(stems) == 1 and stems[0] in by_id and not part_of_others(pname, cols[5] if len(cols) > 5 else ""):
                comp = by_id[stems[0]]
                single.append((attr, stems[0], comp.names.get("en", "")))
            else:
                continue
        if "en" not in comp.names:
            continue
        matched += 1
        sources.append((attr, comp.src, comp.cid, comp.pkg, "metainfo" if comp.metainfo else "desktop-file", comp.project_license))
        en_name = comp.names["en"]
        en_words = list(dict.fromkeys(k.lower() for k in comp.keywords.get("en", [])))
        # (English's row always: the name a cell shows when the shell's
        # language has none of its own.)
        for lang in ORDER:
            name = comp.names.get(lang, "")
            words = list(dict.fromkeys(k.lower() for k in comp.keywords.get(lang, [])))
            if lang != "en":
                if name == en_name:
                    name = ""
                # (English's words are searched in every language.)
                words = [w for w in words if w not in en_words]
                if not name and not words:
                    continue
            rows.append((attr, lang, name, ";".join(words)))

with open(out_path + ".tmp", "w", encoding="utf-8") as f:
    f.write(
        f"golem-pkg-names-v1\t{time.strftime('%Y-%m-%d')}\tflathub:{len(flathub)}\tdebian-dep11:{len(debian)}\tmatched:{matched}\n"
    )
    for attr, lang, name, words in rows:
        f.write(f"{attr}\t{lang}\t{name}\t{words}\n")
os.replace(out_path + ".tmp", out_path)
print(f">> wrote {out_path}: {matched} apps ({len(aliased)} by aliases.tsv), {len(rows)} lines", file=sys.stderr)

# Where each app's words came from, beside the table.
sources_path = (out_path[: -len(".tsv")] if out_path.endswith(".tsv") else out_path) + ".sources.tsv"
desktop_only = sum(1 for s in sources if s[4] == "desktop-file")
with open(sources_path + ".tmp", "w", encoding="utf-8") as f:
    f.write(
        f"golem-pkg-names-sources-v1\t{time.strftime('%Y-%m-%d')}\tapps:{len(sources)}"
        f"\tflathub:{sum(1 for s in sources if s[1] == 'flathub')}"
        f"\tdebian-dep11:{sum(1 for s in sources if s[1] == 'debian-dep11')}\tdesktop-file-only:{desktop_only}\n"
    )
    for row in sources:
        f.write("\t".join(row) + "\n")
os.replace(sources_path + ".tmp", sources_path)
print(f">> wrote {sources_path}: {len(sources)} apps, {desktop_only} from a desktop file alone", file=sys.stderr)
for attr in sorted(set(aliases) - aliased):
    print(f"   alias {attr}: not in the index", file=sys.stderr)
# (PKG_NAMES_SINGLE=1: the packages named by their one desktop file, to read
# over — the matches no name confirms.)
if os.environ.get("PKG_NAMES_SINGLE"):
    for attr, desktop, name in single:
        print(f"   one desktop file: {attr} -> {desktop} ({name})", file=sys.stderr)
