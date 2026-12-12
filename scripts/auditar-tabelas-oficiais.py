#!/usr/bin/env python3
r"""
auditar-tabelas-oficiais.py — Auditoria de FONTE das tabelas derivadas do layout Receita.

Não audita o read-xml nem o ContÁgil: audita as tabelas que ambos usam para
traduzir CÓDIGOS do XML em DESCRIÇÕES (CST PIS/COFINS, Natureza BC, NCM, CFOP).

Fontes oficiais:
  NCM      : Portal Único Siscomex / Classif (JSON público)
  CFOP     : CONFAZ — Anexo II do Convênio s/nº 1970 (HTML vigente)
  CST      : EFD-Contribuições Tabelas 4.3.3 / 4.3.4 (informe --cst-csv/--cst-xlsx)
  Natureza : EFD-Contribuições Tabela 4.3.7 + CFOP geradores (informe --natureza-csv)

Princípios:
  * FAIL-SAFE: se a fonte oficial não carregar, a tabela NÃO é acusada — vira SKIP.
  * Tolerante a rustfmt (tuplas multilinha) e a constantes (&str nomeadas).
  * Somente leitura: nada é alterado. Relatório em stdout.

Uso:
  ./auditar-tabelas-oficiais.py
  ./auditar-tabelas-oficiais.py --tabela ncm --ncm-json Tabela_NCM.json
  ./auditar-tabelas-oficiais.py --cst-csv cst_433_434.csv --natureza-csv nat_437.csv
  ./auditar-tabelas-oficiais.py --receita-nfe DadosAdicionais-NFe.csv \
                                --gerado-nfe documentos_fiscais-nfes.csv
"""
import argparse
import csv
import json
import re
import sys
import unicodedata
import zipfile
from collections import Counter, defaultdict
from html import unescape
from html.parser import HTMLParser
from pathlib import Path
from urllib.request import Request, urlopen
import xml.etree.ElementTree as ET

csv.field_size_limit(min(sys.maxsize, 2**31 - 1))
ROOT = Path(__file__).resolve().parent.parent
EXPORT = ROOT / "src" / "export"
NCM_URL = "https://portalunico.siscomex.gov.br/classif/api/publico/nomenclatura/download/json"
CFOP_URL = "https://www.confaz.fazenda.gov.br/legislacao/ajustes/sinief/cfop_cvsn_70_vigente"
ND = "<N/D>"

# ---------------------------------------------------------------- utilitários
def norm(s: str) -> str:
    """Normaliza NBSP, acentos de espaço, múltiplos espaços e o artefato ':.'."""
    s = unicodedata.normalize("NFC", str(s or ""))
    s = s.replace("\xa0", " ").replace("\u202f", " ")
    s = re.sub(r"\s+", " ", s).strip()
    return s.replace(":.", ":").replace(" .", ".")

def sem_pont(s: str) -> str:
    return norm(s).rstrip(".").casefold()

def fetch(url: str, cache: Path, offline: bool) -> bytes | None:
    if cache.exists():
        print(f"  cache: {cache.name}")
        return cache.read_bytes()
    if offline:
        print(f"  SKIP: offline e sem cache {cache.name}")
        return None
    try:
        print(f"  baixando {url[:78]} ...")
        req = Request(url, headers={"User-Agent": "read_xml-audit/1.0"})
        with urlopen(req, timeout=90) as r:
            raw = r.read()
        cache.parent.mkdir(parents=True, exist_ok=True)
        cache.write_bytes(raw)
        return raw
    except Exception as exc:
        print(f"  SKIP: falha ao obter fonte oficial ({exc})")
        return None

def slice_table(text: str, name: str) -> str:
    m = re.search(rf"static\s+{name}\s*:[^=]*=\s*&\[", text)
    if not m:
        return ""
    start = m.end()
    end = text.find("\n];", start)
    return text[start:end if end > 0 else len(text)]

RE_CONST = re.compile(r'const\s+([A-Z_0-9]+)\s*:\s*&str\s*=\s*"((?:[^"\\]|\\.)*)"\s*;', re.S)
RE_TUPLE = re.compile(
    r'\(\s*(\d+)\s*,\s*(?:"((?:[^"\\]|\\.)*)"|([A-Za-z_][A-Za-z_0-9]*))\s*,?\s*\)', re.S)

def parse_rust_table(text: str, name: str) -> dict[int, str]:
    """Tolerante a rustfmt (multilinha) e a valores por constante nomeada."""
    consts = {m.group(1): re.sub(r"\\(.)", r"\1", m.group(2))
              for m in RE_CONST.finditer(text)}
    body = slice_table(text, name)
    out = {}
    for m in RE_TUPLE.finditer(body):
        code = int(m.group(1))
        val = re.sub(r"\\(.)", r"\1", m.group(2)) if m.group(2) is not None else consts.get(m.group(3), "")
        out[code] = val
    return out

def read_xlsx_rows(path: Path) -> list[list[str]]:
    ns = {"s": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
    with zipfile.ZipFile(path) as z:
        shared = []
        if "xl/sharedStrings.xml" in z.namelist():
            for si in ET.fromstring(z.read("xl/sharedStrings.xml")).findall("s:si", ns):
                shared.append("".join(t.text or "" for t in si.iterfind(".//s:t", ns)))
        sheet = next(n for n in sorted(z.namelist())
                     if n.startswith("xl/worksheets/sheet") and n.endswith(".xml"))
        ws = ET.fromstring(z.read(sheet))
        def val(c):
            v = c.find("s:v", ns)
            if v is None or v.text is None:
                el = c.find("s:is", ns)
                return "".join(x.text or "" for x in el.iterfind(".//s:t", ns)) if el is not None else ""
            return shared[int(v.text)] if c.attrib.get("t") == "s" else v.text
        rows = []
        for row in ws.findall(".//s:sheetData/s:row", ns):
            cells = [val(c).strip() for c in row.findall("s:c", ns)]
            if any(cells):
                rows.append(cells)
        return rows

def read_pairs_csv(path: Path) -> dict[int, str]:
    raw = path.read_text(encoding="utf-8-sig", errors="replace")
    d = ";" if raw.count(";") >= raw.count(",") else ","
    out = {}
    for r in csv.reader(raw.splitlines(), delimiter=d):
        if len(r) < 2:
            continue
        digits = re.sub(r"\D", "", r[0])
        if digits and norm(r[1]):
            out[int(digits)] = norm(r[1])
    return out

class _Text(HTMLParser):
    BLOCK = {"p", "div", "tr", "li", "br", "h1", "h2", "h3", "h4"}
    def __init__(self):
        super().__init__(); self.parts = []
    def handle_starttag(self, tag, attrs):
        if tag in self.BLOCK: self.parts.append("\n")
        elif tag in {"td", "th"}: self.parts.append(" ")
    def handle_endtag(self, tag):
        if tag in self.BLOCK: self.parts.append("\n")
    def handle_data(self, data): self.parts.append(data)

def parse_confaz(html: str) -> dict[int, str]:
    p = _Text(); p.feed(html)
    txt = unescape("".join(p.parts))
    out = {}
    for m in re.finditer(r"(?m)^\s*([1-7]\.?[0-9]{3})\s*[-–]\s*(.+?)\s*$", txt):
        code = int(m.group(1).replace(".", ""))
        desc = norm(m.group(2))
        if desc and code not in out:
            out[code] = desc
    return out

def diff_report(local: dict, oficial: dict, titulo: str, exemplos: int) -> dict:
    """Compara tabelas; classifica diferenças de texto em pontuação vs conteúdo."""
    if not oficial:
        print(f"  SKIP {titulo}: fonte oficial indisponível — tabela NÃO acusada.")
        return {"status": "skip"}
    falt = sorted(set(oficial) - set(local))
    sobra = sorted(set(local) - set(oficial))
    pont, texto = [], []
    for c in sorted(set(local) & set(oficial)):
        a, b = local[c], oficial[c]
        if norm(a) == norm(b):
            continue
        (pont if sem_pont(a) == sem_pont(b) else texto).append((c, a, b))
    print(f"  {titulo}: local={len(local)} oficial={len(oficial)}")
    print(f"    ausentes na tabela local : {len(falt)}")
    print(f"    extras na tabela local   : {len(sobra)}")
    print(f"    só pontuação/espaço      : {len(pont)}")
    print(f"    conteúdo divergente      : {len(texto)}")
    for c, a, b in texto[:exemplos]:
        print(f"      [{c}] local   : {a}")
        print(f"      [{c}] oficial : {b}")
        pos = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y),
                   min(len(a), len(b)))
        print(f"      [{c}] primeira diferença em {pos}: "
              f"local={a[pos:pos+40]!r} oficial={b[pos:pos+40]!r}")
    for c, a, b in pont[:exemplos]:
        print(f"      [{c}] pont local={a[-40:]!r} oficial={b[-40:]!r}")
    if falt[:exemplos]:
        print(f"    exemplos ausentes: {falt[:exemplos]}")
    return {"status": "ok", "falt": falt, "sobra": sobra, "pont": pont, "texto": texto}

# ---------------------------------------------------------------- NCM
def audit_ncm(args) -> None:
    print("\n" + "=" * 96)
    print("NCM — Portal Único Siscomex / Classif (fonte oficial)")
    print("=" * 96)
    p = EXPORT / "ncm.rs"
    if not p.exists():
        print("  SKIP: src/export/ncm.rs ausente"); return
    text = p.read_text(encoding="utf-8")
    local = parse_rust_table(text, "NCM_TABLE")
    raw = Path(args.ncm_json).read_bytes() if args.ncm_json else fetch(
        NCM_URL, Path(args.cache_dir) / "ncm.json", args.offline)
    if raw is None:
        print("  SKIP: sem fonte NCM — tabela NÃO acusada."); return
    data = json.loads(raw.decode("utf-8-sig", errors="replace"))
    itens = data.get("Nomenclaturas", [])
    if not itens:
        print("  SKIP: JSON sem 'Nomenclaturas' — tabela NÃO acusada."); return
    vig = {}
    for e in itens:
        dig = re.sub(r"\D", "", str(e.get("Codigo", "")))
        d = norm(re.sub(r"<[^>]+>", "", str(e.get("Descricao", ""))))
        d = re.sub(r"^\s*-+\s*", "", d).strip()
        if dig and d:
            vig[dig] = d
    print(f"  fonte: {len(vig)} níveis | vigência {data.get('Data_Ultima_Atualizacao_NCM','?')}")
    oito = sorted(d for d in vig if len(d) == 8)
    print(f"  códigos de 8 dígitos na fonte : {len(oito)}")
    print(f"  códigos na tabela local       : {len(local)}")
    falt = [d for d in oito if int(d) not in local]
    sobra = [c for c in local if f"{c:08d}" not in vig]
    print(f"    ausentes na tabela local : {len(falt)}  {falt[:args.max_exemplos]}")
    print(f"    sem correspondência      : {len(sobra)} {sobra[:args.max_exemplos]}")

    # Política de concatenação: reproduz a do gerador e mede o artefato ':.'
    artefato, divergentes = 0, []
    for c, desc in local.items():
        digs = f"{c:08d}"
        partes = []
        for n in (4, 5, 6, 7, 8):
            d = vig.get(digs[:n])
            if not d:
                continue
            dd = d if d.endswith((".", "!", "?")) else d + "."
            if not partes or partes[-1] != dd:
                partes.append(dd)
        esperado = norm(" ".join(partes))
        if ":." in desc:
            artefato += 1
        if norm(desc) != esperado:
            divergentes.append((digs, desc, esperado))
    print(f"  artefato ':.' na tabela local : {artefato} código(s)  <-- pontuação")
    print(f"  tabela != reconstrução oficial: {len(divergentes)}")
    for d, a, b in divergentes[:args.max_exemplos]:
        print(f"    [{d}] local  : {a[:110]}")
        print(f"    [{d}] fonte  : {b[:110]}")
    return vig

def classify_ncm_par(rx: str, ct: str, vig: dict, code: str) -> str:
    """Classifica a divergência ContÁgil vs read-xml para um NCM específico."""
    a, b = norm(rx), norm(ct)
    if a == b:
        return "idêntico"
    if a.replace(":.", ":") == b:
        return "pontuação ':.'"
    if sem_pont(a) == sem_pont(b):
        return "pontuação/espaço"
    digs = re.sub(r"\D", "", code).zfill(8)
    niveis = [(n, vig[digs[:n]]) for n in (4, 5, 6, 7, 8) if digs[:n] in vig]
    if not niveis:
        return "código fora da fonte"
    alvo = sem_pont(b)
    for mask in range(1 << len(niveis)):
        if not (mask & (1 << (len(niveis) - 1))):
            continue  # subitem sempre presente
        partes = [d for i, (_, d) in enumerate(niveis) if mask & (1 << i)]
        cand = sem_pont(" ".join(p if p.endswith((".", "!", "?")) else p + "." for p in partes))
        if cand == alvo:
            omitidos = [niveis[i][0] for i in range(len(niveis)) if not mask & (1 << i)]
            return f"ContÁgil omite nível(is) {omitidos}"
    return "outra diferença de conteúdo"

# ---------------------------------------------------------------- CFOP
def audit_cfop(args) -> None:
    print("\n" + "=" * 96)
    print("CFOP — CONFAZ, Anexo II do Convênio s/nº 1970 (fonte oficial)")
    print("=" * 96)
    p = EXPORT / "cfop.rs"
    if not p.exists():
        print("  SKIP: src/export/cfop.rs ausente"); return
    local = parse_rust_table(p.read_text(encoding="utf-8"), "CFOP_TABLE")
    if args.cfop_xlsx:
        rows = read_xlsx_rows(Path(args.cfop_xlsx))
        oficial = {}
        for r in rows:
            if len(r) >= 2 and len(re.sub(r"\D", "", r[0])) == 4:
                oficial[int(re.sub(r"\D", "", r[0]))] = norm(r[1])
    elif args.cfop_html:
        oficial = parse_confaz(Path(args.cfop_html).read_text(encoding="utf-8", errors="replace"))
    else:
        raw = fetch(CFOP_URL, Path(args.cache_dir) / "cfop.html", args.offline)
        oficial = parse_confaz(raw.decode("utf-8", errors="replace")) if raw else {}
    diff_report(local, oficial, "CFOP_TABLE", args.max_exemplos)

# ---------------------------------------------------------------- CST
def audit_cst(args) -> None:
    print("\n" + "=" * 96)
    print("CST PIS/COFINS — EFD-Contribuições Tabelas 4.3.3 / 4.3.4")
    print("=" * 96)
    p = EXPORT / "cst.rs"
    if not p.exists():
        print("  SKIP: src/export/cst.rs ausente"); return
    text = p.read_text(encoding="utf-8")
    local = parse_rust_table(text, "CST_OFICIAL_TABLE")
    oficial = {}
    if args.cst_csv:
        oficial = read_pairs_csv(Path(args.cst_csv))
    elif args.cst_xlsx:
        for r in read_xlsx_rows(Path(args.cst_xlsx)):
            if len(r) >= 2:
                dg = re.sub(r"\D", "", r[0])
                if dg and len(dg) <= 2 and norm(r[1]):
                    oficial[int(dg)] = norm(r[1])
    diff_report(local, oficial, "CST_OFICIAL_TABLE (descrição completa)", args.max_exemplos)
    print("\n  ATENÇÃO — mapping sintético (lookup_cst_pis_cofins_desc):")
    print("    'ISENTO' / 'ISENTA' / 'CRÉDITO/TRIB (MI)' NÃO são a tabela oficial;")
    print("    são abreviações do extrato RFB. A fonte é o próprio extrato,")
    print("    auditado abaixo via --receita/--gerado (cross-tab completo).")
    sint = re.findall(r'(\d+(?:\s*\|\s*\d+)*(?:\.\.=\d+)?)\s*=>\s*"([^"]+)"', text)
    print(f"    {len(sint)} arms de mapeamento sintético detectados no arquivo.")

# ---------------------------------------------------------------- Natureza
def audit_natureza(args) -> None:
    print("\n" + "=" * 96)
    print("Natureza da BC do Crédito — EFD-Contribuições Tabela 4.3.7")
    print("=" * 96)
    p = EXPORT / "natureza.rs"
    if not p.exists():
        print("  SKIP: src/export/natureza.rs ausente"); return
    text = p.read_text(encoding="utf-8")
    nat = parse_rust_table(text, "NATUREZA_BC_TABLE")
    cfops = parse_rust_table(text, "CFOP_NATUREZA_BC_TABLE")
    oficial = read_pairs_csv(Path(args.natureza_csv)) if args.natureza_csv else {}
    diff_report(nat, oficial, "NATUREZA_BC_TABLE (18 códigos)", args.max_exemplos)
    print(f"  CFOP_NATUREZA_BC_TABLE: {len(cfops)} CFOPs geradores de crédito")
    gate = re.search(r"matches!\(cst_code,\s*([^)]+)\)", text)
    print(f"  gate de CST no lookup : {gate.group(1).strip() if gate else '?'}")
    print("    ^ política, não tabela. O cross-tab abaixo mede seu efeito real.")
    return cfops

# ---------------------------------------------------------------- impacto nos CSVs
KEY = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)"
ITEM = "Número do Item : NF Item (Todos)"
COLS = {
    "CST COFINS Descrição : NF Item (Todos)": "cst_cofins",
    "CST PIS Descrição : NF Item (Todos)": "cst_pis",
    "Natureza da Base de Cálculo do Crédito Descrição : NF Item (Todos)": "natureza",
    "Descrição CFOP : NF Item (Todos)": "cfop",
    "Descrição NCM : NF Item (Todos)": "ncm",
}
NCM_CODE = "Código NCM : NF Item (Todos)"
RE_Q = re.compile(r"^'([0-9A-Za-z]{44})'$")

def stream(path: Path):
    raw = path.read_bytes()
    try:
        txt = raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        txt = raw.decode("cp1252", errors="replace")
    lines = txt.splitlines()
    d = ";" if lines[0].count(";") >= lines[0].count(",") else ","
    for row in csv.DictReader(lines, delimiter=d):
        k = (row.get(KEY) or "").strip()
        m = RE_Q.match(k)
        yield (m.group(1) if m else k).upper(), (row.get(ITEM) or "").strip(), row

def audit_impacto(args, vig_ncm: dict | None, cfops_cred: dict | None) -> None:
    pares = [(args.receita_cte, args.gerado_cte, "CTe"),
             (args.receita_nfe, args.gerado_nfe, "NFe")]
    for ref_p, gen_p, tag in pares:
        if not (ref_p and gen_p):
            continue
        print("\n" + "=" * 96)
        print(f"IMPACTO MEDIDO — {tag}: {Path(ref_p).name} vs {Path(gen_p).name}")
        print("=" * 96)
        print("  indexando colunas derivadas do extrato RFB (memória linear)...")
        ref = {}
        for k, it, row in stream(Path(ref_p)):
            ref[(k, it)] = tuple(row.get(c, "") or "" for c in COLS)
        counters = {v: Counter() for v in COLS.values()}
        pont = {v: 0 for v in COLS.values()}
        ncm_kinds, cfop_kinds = Counter(), Counter()
        nat_cfops = Counter()
        exemplos = defaultdict(list)
        total = 0
        for k, it, row in stream(Path(gen_p)):
            r = ref.get((k, it))
            if r is None:
                continue
            total += 1
            code_ncm = norm(row.get(NCM_CODE, ""))
            for (col, nome), rv_raw in zip(COLS.items(), r):
                gv_raw = row.get(col, "") or ""
                rv, gv = norm(rv_raw), norm(gv_raw)
                if rv == gv:
                    if rv_raw != gv_raw:
                        pont[nome] += 1
                    continue
                counters[nome][(rv, gv)] += 1
                if len(exemplos[nome]) < args.max_exemplos:
                    exemplos[nome].append((k, it, rv, gv))
                if nome == "ncm" and vig_ncm:
                    ncm_kinds[classify_ncm_par(gv, rv, vig_ncm, code_ncm)] += 1
                if nome == "cfop":
                    cfop_kinds["pontuação/espaço" if sem_pont(rv) == sem_pont(gv)
                               else "conteúdo"] += 1
                if nome == "natureza" and rv != ND and gv == ND:
                    nat_cfops[norm(row.get("Código CFOP : NF Item (Todos)", ""))] += 1
        print(f"  linhas comparadas: {total}")
        for nome, cnt in counters.items():
            n = sum(cnt.values())
            print(f"\n  [{nome}] só pontuação/espaço (normalizado): {pont[nome]}")
            print(f"\n  [{nome}] {n} divergência(s) | {len(cnt)} par(es) distinto(s)")
            for (rv, gv), q in cnt.most_common(args.max_exemplos):
                print(f"    {q:>7}  RFB={rv[:58]!r}")
                print(f"             local={gv[:58]!r}")
        if ncm_kinds:
            print("\n  NCM — classificação da causa:")
            for kind, q in ncm_kinds.most_common():
                print(f"    {q:>7}  {kind}")
        if cfop_kinds:
            print("\n  CFOP — classificação da causa:")
            for kind, q in cfop_kinds.most_common():
                print(f"    {q:>7}  {kind}")
        if nat_cfops:
            print("\n  Natureza BC — CFOPs onde RFB preenche e local devolve <N/D>:")
            for c, q in nat_cfops.most_common(args.max_exemplos):
                if not c.isdigit():
                    presente = "n/a (colapsado)"
                else:
                    presente = "SIM" if cfops_cred and int(c) in cfops_cred else "não"
                print(f"    {q:>7}  CFOP {c} | na tabela de créditos: {presente}")
            print("    Se 'SIM', a causa é o GATE de CST (política), não a tabela.")

def main() -> int:
    ap = argparse.ArgumentParser(description="Auditoria de fonte das tabelas derivadas (RFB/CONFAZ).")
    ap.add_argument("--tabela", choices=["todas", "ncm", "cfop", "cst", "natureza"], default="todas")
    ap.add_argument("--ncm-json"); ap.add_argument("--cfop-html"); ap.add_argument("--cfop-xlsx")
    ap.add_argument("--cst-csv"); ap.add_argument("--cst-xlsx"); ap.add_argument("--natureza-csv")
    ap.add_argument("--offline", action="store_true")
    ap.add_argument("--cache-dir", default=str(Path.home() / ".cache" / "read_xml_audit"))
    ap.add_argument("--receita-cte"); ap.add_argument("--gerado-cte")
    ap.add_argument("--receita-nfe"); ap.add_argument("--gerado-nfe")
    ap.add_argument("--max-exemplos", type=int, default=5)
    a = ap.parse_args()
    for _name in ("ncm_json", "cfop_html", "cfop_xlsx", "cst_csv", "cst_xlsx", "natureza_csv"):
        _v = getattr(a, _name, None)
        if _v and not Path(_v).exists():
            print(f"  SKIP: arquivo de entrada nao encontrado: {_v} (--{_name.replace('_', '-')})")
            setattr(a, _name, None)
    if not EXPORT.exists():
        print("Erro: execute a partir do projeto read_xml (src/export ausente).", file=sys.stderr)
        return 1
    vig = cfops = None
    if a.tabela in ("todas", "ncm"):
        vig = audit_ncm(a)
    if a.tabela in ("todas", "cfop"):
        audit_cfop(a)
    if a.tabela in ("todas", "cst"):
        audit_cst(a)
    if a.tabela in ("todas", "natureza"):
        cfops = audit_natureza(a)
    audit_impacto(a, vig, cfops)
    print("\n" + "=" * 96)
    print("Auditoria concluída. Nenhum arquivo foi alterado.")
    print("Tabelas com fonte oficial indisponível foram marcadas SKIP (não acusadas).")
    print("=" * 96)
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
