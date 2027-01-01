"""Draws the wordmark, icons, headings and numbers of the README as SVG files next to this script.

    cargo build --example outline
    python assets/readme/make.py target/debug/examples/outline.exe

Text becomes paths, so nobody needs the fonts to see it. To draw it you need Inter and Playfair Display.
"""
import os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
SANS, SERIF = "Inter|700|0", "Playfair Display|600|1"
THEMES = {
    # text, quiet text, dots that are off, gradient of dots that are on
    "light": ("#12121c", "#62627a", "#12121c", ("#7a5cff", "#3a1fc4")),
    "dark": ("#f4f4fa", "#9c9cb4", "#ffffff", ("#b8a9ff", "#7257ff")),
}

WORDS = {
    "en": dict(
        claim="Finds any file before you *finish typing.*",
        about="A file search, a taskbar and a small hub for Windows",
        numbers=("typical search", "CPU while idle", "the whole program", "files on the test PC"),
        decimal=".", get="Download for Windows",
        heads=dict(search="Search *as you type*", bar="A taskbar *of its own*", hub="The hub *up top*", recorder="A recorder *for reels*", tools="Three more *tools*",
                   get="Get *Zack*", fast="Why it is *fast*", know="Good *to know*", build="Build it *yourself*"),
    ),
    "de": dict(
        claim="Findet jede Datei, *bevor du fertig tippst.*",
        about="Dateisuche, Taskleiste und ein kleiner Hub für Windows",
        numbers=("typische Suche", "CPU im Leerlauf", "das ganze Programm", "Dateien auf dem Test-PC"),
        decimal=",", get="Für Windows laden",
        heads=dict(search="Suchen *beim Tippen*", bar="Eine *eigene* Taskleiste", hub="Der Hub *oben am Rand*", recorder="Ein Rekorder *für Reels*", tools="Drei weitere *Werkzeuge*",
                   get="Zack *holen*", know="Gut *zu wissen*"),
    ),
    "es": dict(
        claim="Encuentra tus archivos *antes de que termines.*",
        about="Un buscador, una barra de tareas y un pequeño hub para Windows",
        numbers=("búsqueda típica", "CPU en reposo", "todo el programa", "archivos en el PC de prueba"),
        decimal=",", get="Descargar para Windows",
        heads=dict(search="Busca *mientras escribes*", bar="Una barra *propia*", hub="El hub *de arriba*", recorder="Una grabadora *para reels*", tools="Tres herramientas *más*",
                   get="Consigue *Zack*", know="Conviene *saber*"),
    ),
    "fr": dict(
        claim="Trouve vos fichiers *avant la fin du mot.*",
        about="Une recherche, une barre des tâches et un petit hub pour Windows",
        numbers=("recherche typique", "CPU au repos", "le programme entier", "fichiers sur le PC de test"),
        decimal=",", get="Télécharger pour Windows",
        heads=dict(search="Cherchez *en tapant*", bar="Une barre *bien à elle*", hub="Le hub *tout en haut*", recorder="Un enregistreur *pour reels*", tools="Trois outils *de plus*",
                   get="Installer *Zack*", know="Bon *à savoir*"),
    ),
}

BIG = {
    "Z": "######## ######## ......## .....##. ....##.. ...##... ..##.... .##..... ##...... ######## ########",
    "A": "..####.. .######. ##....## ##....## ##....## ######## ######## ##....## ##....## ##....## ##....##",
    "C": ".######. ######## ##....## ##...... ##...... ##...... ##...... ##...... ##....## ######## .######.",
    "K": "##....## ##...##. ##..##.. ##.##... ####.... ####.... ##.##... ##..##.. ##...##. ##....## ##....##",
}
# The digits of Zack's clock and timer.
SMALL = {
    "0": ".###. #...# #...# #...# #...# #...# .###.",
    "1": "..#.. .##.. ..#.. ..#.. ..#.. ..#.. .###.",
    "2": ".###. #...# ....# ...#. ..#.. .#... #####",
    "3": "####. ....# ....# .###. ....# ....# ####.",
    "5": "##### #.... ####. ....# ....# #...# .###.",
    "9": ".###. #...# #...# .#### ....# ....# .###.",
    ".": ". . . . . . #",
    ",": ". . . . . . #",
}
ICONS = {
    "search": "...####.... ..#....#... .#......#.. .#......#.. .#......#.. .#......#.. ..#....#... ...####.#.. .........#. ..........# ...........",
    "bar": "########### #.........# #.........# #.........# #.........# #.........# #.........# ########### ........... ##.#####.## ##.#####.##",
    "hub": "########### .#.......#. .#.#.#.#.#. .#.......#. .#.......#. .#.......#. ..#######.. ........... ........... ........... ...........",
    "recorder": "..#######.. ..#.....#.. ..#.###.#.. ..#.###.#.. ..#.###.#.. ..#.....#.. ..#######.. ..#.....#.. ..#.....#.. ..#######.. ...........",
    "tools": "####...#### #..#...#..# #..#...#..# ####...#### ........... ........... ........... ####.....#. #..#....### #..#.....#. ####.......",
    "get": ".....#..... .....#..... .....#..... .....#..... .#...#...#. ..#..#..#.. ...#.#.#... ....###.... .....#..... ........... .#########.",
    "fast": ".......##.. ......##... .....##.... ....##..... ...#######. .......##.. ......##... .....##.... ....##..... ...##...... ...........",
    "know": "...#####... ..#.....#.. .#...#...#. #.........# #....#....# #....#....# #....#....# #....#....# .#.......#. ..#.....#.. ...#####...",
    "build": "........... ........... ...#...#... ..#...#.#.. .#....#..#. #....#....# .#..#....#. ..#.#...#.. ...#...#... ........... ...........",
    "music": "....####### ....#.....# ....####### ....#.....# ....#.....# ....#.....# ....#.....# ..###...### .####..#### .####..#### ..##....##.",
    "mixer": ".#...#...#. .#...#...#. ###..#...#. ###..#...#. .#...#..### .#...#..### .#..###..#. .#..###..#. .#...#...#. .#...#...#. ...........",
    "timer": "....###.... .....#..... ...#####... ..#.....#.. .#...#...#. .#...#...#. .#...##..#. .#.......#. ..#.....#.. ...#####... ...........",
    "list": "##..####### ##..####### ........... ........... ##..####### ##..####### ........... ........... ##..#####.. ##..#####.. ...........",
    "clipboard": "...#####... .###...###. .#.#####.#. .#.......#. .#.#####.#. .#.......#. .#.#####.#. .#.......#. .#.###...#. .#.......#. .#########.",
    "shelf": ".####...... #....#..... #.....##### #.........# #....#....# #....#....# #.#..#..#.# #..#.#.#..# #...###...# #....#....# ###########",
    "banner": ".....#..... ...#####... ..#.....#.. ..#.....#.. ..#.....#.. ..#.....#.. .#.......#. .#.......#. ########### ....###.... ...........",
    "discord": "...#####... ..#.....#.. .#.......#. #.........# #.........# ###.....### ###.....### ###.....### .##.....##. ........#.. .....###...",
    "planner": "..#.....#.. ########### #.........# ########### #.........# #.##.##...# #.........# #.##.##.#.# #.........# ########### ...........",
    "downloader": "########### #.........# #...#.....# #...##....# #...###...# #...##....# #...#.....# #.........# ########### ........... .#########.",
    "board": "........##. .......#..# ......#..#. .....#..#.. ....#..#... ...#..#.... ..#..#..... .#.##...... .###....... ........... .....######",
    "panel": "..########. .#.....#### .#.....#### ..########. ........... ........... .########.. ####.....#. ####.....#. .########.. ...........",
    "key": ".#########. #.........# #.###.###.# #.###.###.# #.###.###.# #.........# #.###.###.# #.###.###.# #.###.###.# #.........# .#########.",
}


class Text:
    """Asks the outline tool for all lines at once."""
    def __init__(self, tool):
        self.tool, self.known = tool, {}

    def load(self, wanted):
        wanted = [w for w in dict.fromkeys(wanted) if w not in self.known]
        out = subprocess.run([self.tool], input="\n".join(wanted), capture_output=True, encoding="utf8", check=True).stdout.splitlines()
        for w, line in zip(wanted, out, strict=True):
            width, path = line.split("|", 1)
            self.known[w] = float(width), path

    @staticmethod
    def parts(s, size):
        """`*words*` between stars are set in the italic serif, which looks smaller and gets a little more size."""
        return [f"{SERIF}|{size * 1.08:g}|{p}" if i % 2 else f"{SANS}|{size}|{p}" for i, p in enumerate(s.split("*")) if p]

    def line(self, s, size, x, y, fill, accent=None, align=0.0, font=None):
        parts = [f"{font}|{size}|{s}"] if font else self.parts(s, size)
        self.load(parts)
        width = sum(self.known[p][0] for p in parts)
        at, out = x - width * align, ""
        for p in parts:
            w, path = self.known[p]
            color = accent if accent and p.startswith(SERIF) else fill
            out += f'<path transform="translate({at:.1f} {y})" fill="{color}" d="{path}"/>'
            at += w
        return out, width


def dots(pattern, x, y, pitch, on, off=None, r=0.45):
    out = ""
    for row, bits in enumerate(pattern.split()):
        for col, b in enumerate(bits):
            if b == "#" or off:
                paint = on if b == "#" else off
                out += f'<circle cx="{x + (col + .5) * pitch:g}" cy="{y + (row + .5) * pitch:g}" r="{pitch * r:g}" {paint}/>'
    return out


def save(name, w, h, body, style=""):
    style = f"<style>{style}</style>" if style else ""
    with open(os.path.join(HERE, name + ".svg"), "w", encoding="utf8", newline="\n") as f:
        f.write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:g} {h:g}" width="{w:g}" height="{h:g}">{style}{body}</svg>\n')


def gradient(name, colors, y1, y2):
    return (f'<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="0" y1="{y1}" x2="0" y2="{y2}">'
            f'<stop stop-color="{colors[0]}"/><stop offset="1" stop-color="{colors[1]}"/></linearGradient>')


def hero(t, lang, theme):
    ink, quiet, off, colors = THEMES[theme]
    w, pitch, rows, cols = 1200, 15, 17, 80
    word = [BIG[c].split() for c in "ZACK"]
    left, top = (cols - 41) // 2, 3
    body = f'<defs>{gradient("g", colors, top * pitch, (top + 11) * pitch)}'
    body += f'<pattern id="p" width="{pitch}" height="{pitch}" patternUnits="userSpaceOnUse"><circle cx="7.5" cy="7.5" r="5.4" fill="{off}"/></pattern>'
    body += '<radialGradient id="r" cx=".5" cy=".5" r=".5"><stop stop-color="#fff"/><stop offset=".55" stop-color="#fff" stop-opacity=".6"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient>'
    body += f'<mask id="m"><rect width="{w}" height="{rows * pitch}" fill="url(#r)"/></mask></defs>'
    body += f'<rect width="{w}" height="{rows * pitch}" fill="url(#p)" opacity=".09" mask="url(#m)"/>'
    # Column by column, once, and then it rests. Never quite invisible, in case nothing moves.
    for n, letter in enumerate(word):
        for col in range(8):
            c = left + n * 11 + col
            circles = "".join(f'<circle cx="{(c + .5) * pitch:g}" cy="{(top + r + .5) * pitch:g}" r="6"/>' for r in range(11) if letter[r][col] == "#")
            body += f'<g fill="url(#g)" style="animation-delay:{(n * 11 + col) * 18}ms">{circles}</g>'
    line, width = t.line(WORDS[lang]["claim"], 46, w / 2, 322, ink, colors[0] if theme == "dark" else colors[1], .5)
    about, _ = t.line(WORDS[lang]["about"], 22, w / 2, 368, quiet, align=.5, font="Inter|500|0")
    assert width < w, (lang, width)
    style = "@keyframes on{from{opacity:.2}to{opacity:1}}g{animation:on .32s ease-out both}@media(prefers-reduced-motion:reduce){g{animation:none}}"
    save(f"hero-{lang}-{theme}", w, 392, body + line + about, style)


def numbers(t, lang, theme):
    ink, quiet, off, colors = THEMES[theme]
    words, pitch, w = WORDS[lang], 9, 1200
    body = f'<defs>{gradient("g", colors, 12, 12 + 7 * pitch)}</defs>'
    for i, (value, unit) in enumerate([("5", "ms"), ("0", "%"), ("2.0", "MB"), ("5.9", {"en": "million", "de": "Mio.", "es": "millones", "fr": "millions"}[lang])]):
        value = value.replace(".", words["decimal"])
        glyphs = [SMALL[c].split() for c in value]
        long = sum((len(g[0]) + 1) * pitch for g in glyphs) - pitch
        middle = w * (i + .5) / 4
        _, wide = t.line(unit, 25, 0, 0, ink)
        x = middle - (long + 12 + wide) / 2
        for g in glyphs:
            faint = None if len(g[0]) == 1 else f'fill="{off}" opacity=".1"'
            body += dots(" ".join(g), x, 12, pitch, 'fill="url(#g)"', faint)
            x += (len(g[0]) + 1) * pitch
        body += t.line(unit, 25, x - pitch + 12, 12 + 7 * pitch - 1, ink)[0]
        body += t.line(words["numbers"][i], 20, middle, 116, quiet, align=.5, font="Inter|500|0")[0]
    save(f"numbers-{lang}-{theme}", w, 132, body)


def heading(t, lang, theme, name):
    ink, _, off, colors = THEMES[theme]
    pitch = 4
    body = f'<defs>{gradient("g", colors, 6, 6 + 11 * pitch)}</defs>'
    body += dots(ICONS[name], 0, 6, pitch, 'fill="url(#g)"', f'fill="{off}" opacity=".07"')
    line, width = t.line(WORDS[lang]["heads"][name], 38, 62, 42, ink, colors[0] if theme == "dark" else colors[1])
    save(f"{name}-{lang}-{theme}", round(62 + width + 6), 58, body + line)


def icon(name):
    # One colour that is easy to see on white and on black.
    body = f'<defs>{gradient("g", ("#8f79ff", "#6a4dff"), 0, 44)}</defs>'
    save(f"icon-{name}", 44, 44, body + dots(ICONS[name], 0, 0, 4, 'fill="url(#g)"', 'fill="#8080a0" opacity=".13"'))


def button(t, lang):
    line, width = t.line(WORDS[lang]["get"], 21, 74, 39.5, "#fff", font="Inter|600|0")
    w = round(width + 74 + 30)
    body = f'<defs>{gradient("g", ("#7a5cff", "#4a2be0"), 0, 64)}</defs><rect width="{w}" height="64" rx="32" fill="url(#g)"/>'
    save(f"button-{lang}", w, 64, body + dots(ICONS["get"], 27, 15.5, 3, 'fill="#fff"') + line)


def main():
    for p in ICONS.values():
        assert [len(r) for r in p.split()] == [11] * 11, p
    t = Text(os.path.abspath(sys.argv[1]))
    for lang, words in WORDS.items():
        for theme in THEMES:
            hero(t, lang, theme)
            numbers(t, lang, theme)
            for name in words["heads"]:
                heading(t, lang, theme, name)
        button(t, lang)
    for name in ICONS:
        if name not in WORDS["en"]["heads"]:
            icon(name)


if __name__ == "__main__":
    main()
