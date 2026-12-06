#!/usr/bin/env python3
"""The lab's charts at the TCL's own pixels (3840x2160), as SVG for resvg.
    charts.py <outdir> <photo.jpg>
Writes calib.svg (four white squares on black) and page.svg (the test page),
and boxes.json: every measured box in SCREEN pixels."""
import json, sys

W, H = 3840, 2160
out, photo = sys.argv[1], sys.argv[2]
boxes = {}

# Calibration: four squares, their centres the homography's points.
calib_pts = {"tl": (600, 400), "tr": (3240, 400), "br": (3240, 1760), "bl": (600, 1760)}
svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{H}"><rect width="{W}" height="{H}" fill="#000"/>']
for k, (x, y) in calib_pts.items():
    svg.append(f'<rect x="{x - 60}" y="{y - 60}" width="120" height="120" fill="#fff"/>')
svg.append("</svg>")
open(f"{out}/calib.svg", "w").write("\n".join(svg))

PROSE = [
    "Una hoja no brilla: devuelve la luz que recibe. Por eso el papel",
    "descansa la vista. Su blanco no es blanco, es el color de la fibra",
    "y de los años; su negro no es negro, es tinta que se hundió en el",
    "grano y se abrió apenas en los bordes de cada letra. Nada en una",
    "página es perfectamente plano: la pulpa deja nubes suaves, el",
    "prensado deja un diente fino que la luz rasante revela, y el tiempo",
    "amarillea primero lo que más tocó el aire. Leer en papel es leer",
    "en un objeto: la letra está en la superficie, no detrás de un vidrio.",
    "Esta prueba busca eso en una pantalla: un blanco cálido que no",
    "encandile, una tinta firme, colores callados como los de la imprenta",
    "y una textura que se note sin molestar.",
]
svg = [f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{W}" height="{H}">',
       f'<rect width="{W}" height="{H}" fill="#ffffff"/>']
svg.append('<text x="160" y="230" font-family="Liberation Serif" font-weight="bold" font-size="84" fill="#111">La hoja</text>')
for i, line in enumerate(PROSE):
    svg.append(f'<text x="160" y="{330 + i * 56}" font-family="Liberation Serif" font-size="38" fill="#1a1a1a">{line}</text>')
svg.append('<text x="160" y="1000" font-family="Liberation Serif" font-size="24" fill="#333">Letra chica: notas al pie, fechas, la numeración de una página antigua. 1 2 3 4 5 6 7 8 9 0</text>')
svg.append('<text x="160" y="1080" font-family="Inter" font-size="34" fill="#202124">Interfaz: Configuración · Pantallas · Filtros · Papel · Intensidad 80 %</text>')
boxes["text"] = [150, 280, 1500, 960]
boxes["paperfield"] = [1560, 1120, 1900, 1520]
# Grey ramp, 11 steps of sRGB.
for i in range(11):
    v = round(255 * i / 10)
    x = 1980 + i * 120
    svg.append(f'<rect x="{x}" y="160" width="112" height="112" fill="rgb({v},{v},{v})"/>')
    boxes[f"grey{i * 10}"] = [x + 26, 186, x + 86, 246]
colours = {"red": "#D32F2F", "orange": "#F57C00", "yellow": "#FBC02D", "green": "#388E3C", "blue": "#1976D2", "purple": "#7B1FA2", "skin": "#E0AC8C", "sky": "#81D4FA"}
for i, (k, c) in enumerate(colours.items()):
    x = 1980 + i * 160
    svg.append(f'<rect x="{x}" y="320" width="148" height="148" fill="{c}"/>')
    boxes[k] = [x + 34, 354, x + 114, 434]
svg.append(f'<image x="1980" y="520" width="1280" height="720" preserveAspectRatio="xMidYMid slice" xlink:href="{photo}"/>')
boxes["photo"] = [1980, 520, 3260, 1240]
# The measuring band.
svg.append('<rect x="160" y="1600" width="620" height="400" fill="#ffffff" stroke="#888" stroke-width="2"/>')
boxes["white"] = [240, 1680, 700, 1920]
svg.append('<rect x="780" y="1600" width="620" height="400" fill="#000000"/>')
boxes["black"] = [860, 1680, 1320, 1920]
svg.append('<rect x="1400" y="1600" width="620" height="400" fill="rgb(188,188,188)"/>')  # 50 % light
boxes["grey50light"] = [1480, 1680, 1940, 1920]
for i in range(0, 620, 2):  # 1 px line pairs
    svg.append(f'<rect x="{2020 + i}" y="1600" width="1" height="400" fill="#000"/>')
boxes["lines"] = [2060, 1680, 2600, 1920]
svg.append('<defs><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>')
svg.append('<rect x="2640" y="1600" width="620" height="400" fill="url(#g)"/>')
boxes["ramp"] = [2660, 1680, 3240, 1920]
svg.append("</svg>")
open(f"{out}/page.svg", "w").write("\n".join(svg))
json.dump({"size": [W, H], "calib": calib_pts, "boxes": boxes}, open(f"{out}/boxes.json", "w"), indent=1)
print("charts written")
