#!/usr/bin/env python3
"""Genera el tema oscuro a partir de las hojas de estilo existentes (ADR-0025).

Por cada `frontend/public/src/css/<x>.css` escribe `css/dark/<x>.css` con SOLO las declaraciones
de color, re-mapeadas y con selectores bajo `html[data-theme="dark"]`. Así las 13k líneas de CSS
heredado obtienen modo oscuro sin reescribirse; lo nuevo usa las variables --kl-* de kl-ui.css.

Reglas de mapeo (HSL):
- Fondos claros (L > .82): la "tarjeta blanca" pasa a superficie oscura y cuanto más gris era en
  claro, más clara queda en oscuro (hover/selección siguen destacando). Tintes saturados (lila,
  verde suave…) conservan el tono con poca luminosidad.
- Texto oscuro/grisáceo → texto claro (jerarquía preservada). Texto de color oscuro (rojo, morado)
  sube de luminosidad para ser legible.
- Bordes claros → bordes oscuros sutiles.
- Colores medios/saturados (botones, estados) y blanco sobre botones no cambian.

Uso: python3 frontend/scripts/gen_dark_css.py   (re-ejecutar tras editar cualquier CSS)
"""
import colorsys, pathlib, re

ROOT = pathlib.Path(__file__).resolve().parents[1] / "public/src/css"
OUT = ROOT / "dark"
SKIP = {"kl-ui.css"}
PREFIX = 'html[data-theme="dark"]'
WHERE = ':where(html[data-theme="dark"])'
PAGE_BG = "#0f1117"  # fondo de página (más oscuro que las tarjetas)
PAGE_BG_VAR = re.compile(r"^--(?:color-)?(?:background|bg|page-bg|body-bg)(?:-color)?$", re.I)
PAGE_SEL = re.compile(r"^(?:html|body|html\s*,\s*body|body\s*,\s*html|\.main-container)$", re.I)

NAMED = {"white": "#ffffff", "black": "#000000", "whitesmoke": "#f5f5f5", "gainsboro": "#dcdcdc",
         "lightgray": "#d3d3d3", "lightgrey": "#d3d3d3", "silver": "#c0c0c0", "gray": "#808080",
         "grey": "#808080", "darkgray": "#a9a9a9", "dimgray": "#696969", "ghostwhite": "#f8f8ff",
         "aliceblue": "#f0f8ff", "snow": "#fffafa", "ivory": "#fffff0", "linen": "#faf0e6"}
COLOR_RE = re.compile(r"#[0-9a-fA-F]{3,8}\b|rgba?\([^)]*\)|\b(?:%s)\b" % "|".join(NAMED), re.I)
COLOR_PROPS = ("color", "background", "background-color", "border", "border-color", "border-top",
               "border-bottom", "border-left", "border-right", "border-top-color", "border-bottom-color",
               "border-left-color", "border-right-color", "outline", "outline-color", "fill", "stroke",
               "caret-color", "column-rule", "text-decoration-color", "accent-color")


def parse(c):
    c = NAMED.get(c.lower(), c)
    if c.startswith("#"):
        h = c[1:]
        if len(h) in (3, 4):
            h = "".join(ch * 2 for ch in h)
        r, g, b = (int(h[i:i + 2], 16) / 255 for i in (0, 2, 4))
        a = int(h[6:8], 16) / 255 if len(h) == 8 else 1.0
        return r, g, b, a
    nums = re.findall(r"[\d.]+%?", c)
    if len(nums) < 3:
        return None
    vals = [float(n[:-1]) * 2.55 if n.endswith("%") else float(n) for n in nums[:3]]
    a = float(nums[3].rstrip("%")) / (100 if nums[3].endswith("%") else 1) if len(nums) > 3 else 1.0
    return vals[0] / 255, vals[1] / 255, vals[2] / 255, a


def fmt(r, g, b, a):
    if a >= 0.999:
        return "#%02x%02x%02x" % tuple(round(max(0, min(1, v)) * 255) for v in (r, g, b))
    return "rgba(%d, %d, %d, %.2f)" % (*(round(max(0, min(1, v)) * 255) for v in (r, g, b)), a)


def remap(c, role):
    p = parse(c)
    if not p:
        return c
    r, g, b, a = p
    h, l, s = colorsys.rgb_to_hls(r, g, b)
    if role == "bg":
        if a < 0.999 and l > 0.9:  # velos blancos translúcidos → velos claros sutiles
            return fmt(1, 1, 1, min(a, 0.08))
        if l <= 0.82:
            return c
        d = 1 - l
        if s > 0.3 and d > 0.03:  # tinte de color (lila, verde suave…)
            return fmt(*colorsys.hls_to_rgb(h, min(0.16 + d * 0.5, 0.3), min(s, 0.45)), a)
        # grises/blancos → superficies gris azulado del tema (#fff → #181b24)
        return fmt(*colorsys.hls_to_rgb(0.63, min(0.118 + d * 0.75, 0.32), 0.2), a)
    if role == "text":
        if l > 0.82:
            return c  # texto claro (sobre botones de color) se queda
        if s < 0.3 or l < 0.2:
            return fmt(*colorsys.hls_to_rgb(0.63, 0.93 - l * 0.55, 0.14), a)
        return fmt(*colorsys.hls_to_rgb(h, max(l, 0.66), min(1, s)), a)
    if role == "border":
        if l <= 0.7:
            return c
        d = 1 - l
        if s > 0.3 and d > 0.03:
            return fmt(*colorsys.hls_to_rgb(h, 0.22 + d * 0.3, min(s, 0.4)), a)
        return fmt(*colorsys.hls_to_rgb(0.63, 0.2 + d * 0.35, 0.16), a)
    return c


def role_of(prop, value):
    p = prop.lower()
    if p.startswith("--"):
        if re.search(r"text|font|fg|ink", p):
            return "text"
        if "border" in p or "line" in p:
            return "border"
        if re.search(r"bg|background|surface|soft|light|card|panel|white", p):
            return "bg"
        pc = parse(COLOR_RE.search(value).group(0)) if COLOR_RE.search(value) else None
        if not pc:
            return None
        l = colorsys.rgb_to_hls(*pc[:3])[1]
        return "bg" if l > 0.82 else ("text" if l < 0.35 else None)
    if p in ("color", "fill", "caret-color", "text-decoration-color"):
        return "text"
    if p.startswith("background"):
        return "bg"
    if p.startswith("border") or p.startswith("outline") or p == "column-rule" or p == "stroke":
        return "border"
    return None


def scope(selector):
    out = []
    for s in split_top(selector):
        s = s.strip()
        if not s:
            continue
        if s.startswith(":root") or s == "html":
            out.append(PREFIX + s[len(":root"):] if s.startswith(":root") else PREFIX)
        elif s.startswith("html"):
            out.append(PREFIX + s[4:])
        else:
            # :where() no suma especificidad: la regla oscura empata con su original (y gana por ir
            # después) pero sigue perdiendo ante las reglas más específicas, igual que en claro.
            out.append(f"{WHERE} {s}")
    return ",\n".join(out)


def split_top(sel):
    parts, depth, cur = [], 0, ""
    for ch in sel:
        if ch in "([":
            depth += 1
        elif ch in ")]":
            depth -= 1
        if ch == "," and depth == 0:
            parts.append(cur)
            cur = ""
        else:
            cur += ch
    parts.append(cur)
    return parts


def blocks(css):
    """Itera (prelude, body) de nivel superior respetando llaves anidadas."""
    i, n = 0, len(css)
    while i < n:
        j = css.find("{", i)
        if j < 0:
            return
        prelude = css[i:j].strip()
        depth, k = 1, j + 1
        while k < n and depth:
            if css[k] == "{":
                depth += 1
            elif css[k] == "}":
                depth -= 1
            k += 1
        yield prelude, css[j + 1:k - 1]
        i = k


def convert(css, indent=""):
    out = []
    for prelude, body in blocks(css):
        prelude = re.sub(r"^(?:@import[^;]*;|@charset[^;]*;|\s)+", "", prelude).strip()
        if prelude.startswith("@media") or prelude.startswith("@supports"):
            inner = convert(body, indent + "  ")
            if inner:
                out.append(f"{indent}{prelude} {{\n{inner}\n{indent}}}")
            continue
        if prelude.startswith("@"):
            continue  # keyframes, font-face, page…
        decls = []
        for d in re.split(r";(?![^(]*\))", body):
            if ":" not in d:
                continue
            prop, value = d.split(":", 1)
            prop, value = prop.strip(), value.strip()
            if not (prop.lower() in COLOR_PROPS or prop.startswith("--")):
                continue
            role = role_of(prop, value)
            if not role or not COLOR_RE.search(value):
                continue
            page_bg = role == "bg" and (PAGE_BG_VAR.match(prop) or PAGE_SEL.match(prelude))
            new = COLOR_RE.sub(lambda m: PAGE_BG if page_bg and remap(m.group(0), role) != m.group(0) else remap(m.group(0), role), value)
            if new != value:
                decls.append(f"{indent}  {prop}: {new};")
        if decls:
            out.append(f"{indent}{scope(prelude)} {{\n" + "\n".join(decls) + f"\n{indent}}}")
    return "\n".join(out)


PAGES = ROOT.parents[1] / "app"
INLINE = {  # valor en línea → token del tema (se aplica con !important: el estilo en línea gana si no)
    "background": {"#fff": "var(--kl-surface)", "#ffffff": "var(--kl-surface)", "white": "var(--kl-surface)",
                   "#fafafa": "var(--kl-surface-2)", "#f9fafb": "var(--kl-surface-2)", "#f8f9fa": "var(--kl-surface-2)",
                   "#f5f5f5": "var(--kl-surface-2)", "#eef2ff": "var(--kl-primary-soft)", "#e0e7ff": "var(--kl-primary-soft)",
                   "#e8f5e9": "var(--kl-success-soft)", "#ffebeb": "var(--kl-danger-soft)", "#ffcdd2": "var(--kl-danger-soft)",
                   "#e6f7ff": "var(--kl-primary-soft)"},
    "color": {"#333": "var(--kl-text)", "#555": "var(--kl-text)", "#374151": "var(--kl-text)", "#312e81": "var(--kl-primary-text)",
              "#666": "var(--kl-muted)", "#888": "var(--kl-muted)", "#999": "var(--kl-muted)", "#aaa": "var(--kl-muted)",
              "#6b7289": "var(--kl-muted)", "#1e40af": "var(--kl-primary-text)", "#1b5e20": "var(--kl-success)"},
    "border": {"#ddd": "var(--kl-border)", "#e5e7eb": "var(--kl-border)", "#eee": "var(--kl-border)", "#e0e0e0": "var(--kl-border)"},
}


def inline_rules():
    out = []
    for prop, table in INLINE.items():
        props = ("background", "background-color") if prop == "background" else (prop,)
        for value, token in table.items():
            sels = []
            for pr in props:
                for sp in ("", " "):
                    base = f"{pr}:{sp}{value}"
                    sels += [f'{PREFIX} [style*="{base};"]', f'{PREFIX} [style$="{base}"]']
            decl = {"background": "background-color", "color": "color", "border": "border-color"}[prop]
            out.append(",\n".join(sels) + f" {{ {decl}: {token} !important; }}")
    return "\n".join(out)


def main():
    OUT.mkdir(exist_ok=True)
    (OUT / "_inline.css").write_text("/* GENERADO por frontend/scripts/gen_dark_css.py: estilos en línea (HTML/JS) en tema oscuro. */\n" + inline_rules() + "\n")
    for page in sorted(PAGES.glob("*.html")):
        blocks_css = "\n".join(re.findall(r"<style[^>]*>(.*?)</style>", page.read_text(), flags=re.S))
        if not blocks_css.strip():
            continue
        css = re.sub(r"/\*.*?\*/", "", blocks_css, flags=re.S)
        (OUT / f"page-{page.stem}.css").write_text(f"/* GENERADO desde el <style> de php/{page.name} — no editar a mano. */\n{convert(css)}\n")
        print(f"dark/page-{page.stem}.css")
    for f in sorted(ROOT.glob("*.css")):
        if f.name in SKIP:
            continue
        css = re.sub(r"/\*.*?\*/", "", f.read_text(), flags=re.S)
        css = re.sub(r"@(?:import|charset)\s+(?:url\([^)]*\)|'[^']*'|\"[^\"]*\")[^;]*;", "", css)
        body = convert(css)
        (OUT / f.name).write_text(f"/* GENERADO por frontend/scripts/gen_dark_css.py desde ../{f.name} — no editar a mano. */\n{body}\n")
        print(f"dark/{f.name}: {body.count('{')} reglas")


if __name__ == "__main__":
    main()
