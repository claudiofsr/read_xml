#!/usr/bin/env python3
"""auditar-chave.py — Auditoria independente NFe/CTe: XML (ZIPs/soltos) x CSV.

Constrói grafo DSU independente em Python para validar correlações transitivas
CT-e <-> CT-e e CT-e <-> NF-e, além de validar VB01-10/W16-10 e CSTs RFB.
"""
from __future__ import annotations

import argparse
import csv
import os
import random
import re
import sys
import unicodedata
import zipfile
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from dataclasses import dataclass
from pathlib import Path
import xml.etree.ElementTree as ET

csv.field_size_limit(min(sys.maxsize, 2**31 - 1))

RE_CHAVE = re.compile(r"(?<![0-9A-Za-z])(\d{6}[0-9A-Za-z]{14}\d{24})(?![0-9A-Za-z])")
RE_CHAVE_TEXT = re.compile(r"\d{6}[0-9A-Za-z]{14}\d{24}")
MODELO = {"55": "nfe", "65": "nfe", "57": "cte", "64": "cte", "67": "cte"}
EXCLUI = ("CANCEL", "EVENTO", "_CANC", "INUT")
RAIZES_NFE = {"nfeProc", "NFe"}
RAIZES_CTE = {"cteProc", "CTe", "GTVeProc", "GTVe", "cteSimpProc", "CTeSimp", "cteOSProc", "CTeOS"}
RAIZES_OK = RAIZES_NFE | RAIZES_CTE
VAZIOS = {"", "<N/D>", "N/D"}
NFE_REF_HINTS = (b"refCTe", b"chCTe", b"DFeReferenciado", b"refDFeAnt", b"pagAnt", b"gPagAntecipado", b"chCTeRef")

# Mapeamento oficial RFB (src/export/cst.rs) + palavras-chave da Tabela 4.3.3 / 4.3.4 EFD-Contribuições
CST_SAIDA_RFB = {
    "01": "TRIBUTADO AD VALOREM",
    "02": "TRIBUTADO ALIQ. DIFERENCIADA",
    "03": "TRIBUTADO POR UNIDADE DE MEDIDA",
    "04": "TRIBUTADO MONOFÁSICO",
    "05": "TRIBUTADO SUBST. TRIBUTARIA",
    "06": "TRIBUTADO ALIQ. ZERO",
    "07": "ISENTA",
    "08": "SEM INCIDÊNCIA",
    "09": "COM SUSPENSAO",
    "49": "OUTRAS SAIDAS",
    "98": "OUTRAS OPERAÇÕES",
    "99": "OUTRAS OPERAÇÕES",
}
CST_ENTRADA_RFB = {
    **{f"{c:02d}": "CRÉDITO/TRIB (MI)" for c in (1, *range(50, 57))},
    "02": "TRIBUTADO ALIQ. DIFERENCIADA",
    "03": "TRIBUTADO POR UNIDADE DE MEDIDA",
    "04": "TRIBUTADO MONOFÁSICO",
    "05": "TRIBUTADO SUBST. TRIBUTARIA",
    "06": "AQUISIÇÃO/ALIQ ZERO",
    "07": "ISENTA",
    "08": "AQUISIÇÃO SEM INCIDÊNCIA",
    "09": "AQUISIÇÃO COM SUSPENSÃO",
    "49": "OUTRAS OPERAÇÕES",
    **{f"{c:02d}": "CRÉDITO PRESUMIDO" for c in range(60, 68)},
    "70": "AQUISIÇÃO SEM DIREITO A CRÉDITO",
    "71": "ISENTA",
    "72": "AQUISIÇÃO COM SUSPENSÃO",
    "73": "AQUISIÇÃO/ALIQ ZERO",
    "74": "AQUISIÇÃO SEM INCIDÊNCIA",
    "75": "AQUISIÇÃO POR SUBST. TRIB.",
    "98": "OUTRAS OPERAÇÕES",
    "99": "OUTRAS OPERAÇÕES",
}
CST_PIS_COFINS = {
    "01": ("tributável alíq. básica", ("tributavel", "basica")),
    "02": ("tributável alíq. diferenciada", ("diferenciada",)),
    "03": ("tributável por unidade", ("unidade",)),
    "04": ("monofásica alíq. zero", ("monofasic",)),
    "05": ("substituição tributária", ("substituicao",)),
    "06": ("alíquota zero", ("aliquota zero",)),
    "07": ("isenta", ("isent",)),
    "08": ("sem incidência", ("sem incidencia", "nao incidencia")),
    "09": ("suspensão", ("suspens",)),
    "49": ("outras saídas", ("outras",)),
    **{f"{c:02d}": ("operação com direito a crédito", ("direito a credito",)) for c in range(50, 57)},
    **{f"{c:02d}": ("crédito presumido", ("credito presumido",)) for c in range(60, 68)},
    "70": ("aquisição sem crédito", ("sem direito", "sem credito")),
    "71": ("aquisição isenta", ("isent",)),
    "72": ("aquisição com suspensão", ("suspens",)),
    "73": ("aquisição alíquota zero", ("aliquota zero",)),
    "74": ("aquisição sem incidência", ("sem incidencia", "nao incidencia")),
    "75": ("aquisição com ST", ("substituicao",)),
    "98": ("outras entradas", ("outras",)),
    "99": ("outras operações", ("outras",)),
}

COL_ITEM = ("numero do item",)
COL_VALOR_TOTAL = ("valor total", "soma")
COL_VALOR_PROP = ("valor da nota proporcional",)
NFE_CAMPOS = [
    ("descricao", "descricao", "exato", ("descricao da mercadoria",)),
    ("ncm", "ncm", "digitos", ("codigo ncm",)),
    ("cfop", "cfop", "digitos", ("codigo cfop",)),
    ("valor", "valor", "num", ("valor da nota proporcional",)),
    ("desconto", "desconto", "num", ("valor dos descontos",)),
    ("icms_bc", "ICMS_vBC", "num", ("icms: base de calculo",)),
    ("icms_aliq", "ICMS_pICMS", "aliq", ("icms: aliquota",)),
    ("icms_valor", "ICMS_vICMS", "num", ("icms: valor do tributo",)),
    ("cst_pis", "PIS_CST", "cst", ("cst pis",)),
    ("pis_valor", "PIS_vPIS", "num", ("pis: valor do tributo",)),
    ("cst_cofins", "COFINS_CST", "cst", ("cst cofins",)),
    ("cofins_valor", "COFINS_vCOFINS", "num", ("cofins: valor do tributo",)),
    ("ipi_valor", "IPI_vIPI", "num", ("ipi: valor do tributo",)),
]
CTE_CAMPOS = [
    ("numero", "numero", "digitos", ("numero da nota",)),
    ("data", "data", "data", ("dia da emissao",)),
    ("emit_cnpj", "emit_cnpj", "doc", ("cnpj do contribuinte",)),
    ("dest_cnpj", "dest_cnpj", "doc", ("destinatario do ct-e: cnpj",)),
    ("uf_ini", "uf_ini", "txt", ("uf do inicio",)),
    ("mun_ini", "mun_ini", "txt", ("municipio do inicio",)),
    ("uf_fim", "uf_fim", "txt", ("uf do termino",)),
    ("mun_fim", "mun_fim", "txt", ("municipio do termino",)),
    ("cfop", "cfop", "digitos", ("codigo cfop",)),
    ("valor_total", "valor_total", "num", ("valor total",)),
    ("icms_bc", "ICMS_vBC", "num", ("icms: base de calculo",)),
    ("icms_aliq", "ICMS_pICMS", "aliq", ("icms: aliquota",)),
    ("icms_valor", "ICMS_vICMS", "num", ("icms: valor do tributo",)),
]


@dataclass
class Doc:
    tipo: str
    zip_path: Path | None
    nome: str


# ---------- Utilidades ----------
def norm(s: str) -> str:
    s = unicodedata.normalize("NFKD", s or "")
    return "".join(c for c in s if not unicodedata.combining(c)).lower().strip()


def local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _strip_ns_copy(el: ET.Element) -> ET.Element:
    cp = ET.Element(local(el.tag), dict(el.attrib))
    cp.text = el.text.strip() if el.text and el.text.strip() else None
    for ch in el:
        cp.append(_strip_ns_copy(ch))
    return cp


def _pretty_xml(el: ET.Element | None) -> str:
    if el is None:
        return ""
    clean = _strip_ns_copy(el)
    ET.indent(clean, space="  ")
    return ET.tostring(clean, encoding="unicode")


def child(el: ET.Element | None, name: str) -> ET.Element | None:
    if el is None:
        return None
    for ch in el:
        if local(ch.tag) == name:
            return ch
    return None


def children(el: ET.Element | None, name: str) -> list[ET.Element]:
    return [] if el is None else [ch for ch in el if local(ch.tag) == name]


def any_child(el: ET.Element | None, names: tuple[str, ...]) -> ET.Element | None:
    if el is None:
        return None
    for n in names:
        ch = child(el, n)
        if ch is not None:
            return ch
    return None


def text_of(el: ET.Element | None, name: str) -> str:
    ch = child(el, name)
    return (ch.text or "").strip() if ch is not None and ch.text else ""


def float_of(el: ET.Element | None, name: str) -> float:
    t = text_of(el, name)
    if not t:
        return 0.0
    try:
        return float(t.replace(",", "."))
    except ValueError:
        return 0.0


def limpa(v: str | None) -> str:
    v = (v or "").strip()
    return "" if v in VAZIOS else v


def limpa_chave(v: str | None) -> str:
    v = (v or "").strip().strip("'\"")
    return "" if v in VAZIOS else v


def num(v: str) -> float | None:
    s = (v or "").strip()
    if not s:
        return 0.0
    t = s.replace(".", "").replace(",", ".") if "," in s else s
    try:
        return float(t)
    except ValueError:
        return None


def so_digitos(v: str) -> str:
    return re.sub(r"\D", "", v or "").lstrip("0")


def norm_doc(v: str) -> str:
    return re.sub(r"[^0-9A-Za-z]", "", v or "").upper().lstrip("0")


def valida_chave(chave: str) -> str:
    chave = limpa_chave(chave).upper()
    if not (len(chave) == 44 and RE_CHAVE_TEXT.fullmatch(chave)):
        sys.exit("❌ Chave inválida: deve ter 44 caracteres no formato oficial.")
    return chave


def tipo_da_chave(chave: str) -> str | None:
    return MODELO.get(chave[20:22])


def decode_xml(raw: bytes) -> str:
    if raw.startswith((b"\xff\xfe", b"\xfe\xff")):
        return raw.decode("utf-16", errors="replace")
    if raw.startswith(b"\xef\xbb\xbf"):
        raw = raw[3:]
    head = raw[:256].decode("ascii", errors="ignore")
    m = re.search(r'encoding=["\x27]([^"\x27]+)["\x27]', head, flags=re.I)
    enc = m.group(1) if m else "utf-8"
    try:
        return raw.decode(enc)
    except (LookupError, UnicodeDecodeError):
        return raw.decode("cp1252", errors="replace")


def comparar(
    tipo: str, x: str, c: str, collapse_spaces: bool = False, strict_spaces: bool = False
) -> tuple[bool | None, str]:
    """Retorna (True=ok / False=divergente / None=manual, nota_opcional)."""
    if tipo == "exato":
        if x == c:
            return True, ""
        xc, cc = " ".join(x.split()), " ".join(c.split())
        if xc == cc:
            if strict_spaces:
                return False, ""
            if collapse_spaces:
                return True, ""
            return True, " (--collapse-spaces)"
        return False, ""
    if tipo == "txt":
        return norm(x) == norm(c), ""
    if tipo == "digitos":
        return so_digitos(x) == so_digitos(c), ""
    if tipo == "doc":
        return norm_doc(x) == norm_doc(c), ""
    if tipo == "data":
        y, m, d = (x[:10].split("-") + ["", "", ""])[:3]
        return f"{d}/{m}/{y}" == c, ""
    if tipo in ("num", "aliq"):
        nx, nc = num(x), num(c)
        if nx is None or nc is None:
            return False, ""
        if abs(nx - nc) <= 0.005:
            return True, ""
        return (tipo == "aliq" and abs(nx / 100 - nc) <= 0.0005), ""
    if tipo == "cst":
        cod_raw, _, dir_flag = x.partition("|")
        cod = cod_raw.strip().zfill(2) if cod_raw.strip().isdigit() else ""
        if not cod:
            return (True if c == "" else None), ""
        m = re.match(r"\s*(\d+)", c)
        if m:
            return m.group(1).zfill(2) == cod, ""
        rfb_map = CST_ENTRADA_RFB if dir_flag == "E" else CST_SAIDA_RFB
        expected_rfb = rfb_map.get(cod)
        if expected_rfb and norm(c) == norm(expected_rfb):
            return True, ""
        info = CST_PIS_COFINS.get(cod)
        if info and all(p in norm(c) for p in info[1]):
            return True, ""
        return (False if expected_rfb else None), ""
    return x == c, ""


# ---------- Índice dos ZIPs e XMLs ----------
def indexar_zips(dirs: list[Path]) -> tuple[dict[str, Doc], dict[str, list[Doc]]]:
    """Varre recursivamente os diretórios atrás de *.zip e *.xml soltos."""
    princ: dict[str, Doc] = {}
    outros: dict[str, list[Doc]] = defaultdict(list)
    zips = sorted({
        *(z.resolve() for d in dirs if d.is_dir() for z in d.rglob("*.zip")),
        *(d.resolve() for d in dirs if d.is_file() and d.suffix.lower() == ".zip"),
    })
    xmls = sorted({
        *(x.resolve() for d in dirs if d.is_dir() for x in d.rglob("*.xml")),
        *(d.resolve() for d in dirs if d.is_file() and d.suffix.lower() == ".xml"),
    })

    for xp in xmls:
        m = RE_CHAVE.search(xp.name)
        tipo = MODELO.get(m.group(1)[20:22]) if m else None
        if not tipo:
            continue
        k = m.group(1).upper()
        doc = Doc(tipo, None, str(xp))
        if any(tag in xp.name.upper() for tag in EXCLUI):
            outros[k].append(doc)
        else:
            princ.setdefault(k, doc)

    for zp in zips:
        try:
            with zipfile.ZipFile(zp) as zf:
                for nome in zf.namelist():
                    if not nome.lower().endswith(".xml"):
                        continue
                    m = RE_CHAVE.search(Path(nome).name)
                    tipo = MODELO.get(m.group(1)[20:22]) if m else None
                    if not tipo:
                        continue
                    k = m.group(1).upper()
                    doc = Doc(tipo, zp, nome)
                    if any(tag in nome.upper() for tag in EXCLUI):
                        outros[k].append(doc)
                    else:
                        princ.setdefault(k, doc)
        except zipfile.BadZipFile:
            print(f"⚠️ ZIP corrompido: {zp.name}", file=sys.stderr)
    total_ev = sum(len(v) for v in outros.values())
    print(f"   {len(zips)} ZIP(s) e {len(xmls)} XML(s) soltos lidos | "
          f"{len(princ)} XML(s) principais | {total_ev} cancelamento(s)/evento(s)")
    return princ, outros


def ler_xml(doc: Doc) -> bytes:
    if doc.zip_path is None:
        return Path(doc.nome).read_bytes()
    with zipfile.ZipFile(doc.zip_path) as zf:
        return zf.read(doc.nome)


# ---------- Grafo Independente (DSU) ----------
def _parse_cte_refs_and_status(raw: bytes) -> tuple[str, bool, set[str], set[str]] | None:
    """Extrai de um CT-e: (chave, cancelado, ctes_ref, nfes_ref)."""
    try:
        root = ET.fromstring(decode_xml(raw))
    except ET.ParseError:
        return None
    tag = local(root.tag)
    if tag not in RAIZES_CTE:
        return None
    cte_el = root if tag in ("CTe", "GTVe", "CTeSimp", "CTeOS") else any_child(
        root, ("CTe", "GTVe", "CTeSimp", "CTeOS")
    )
    inf = child(cte_el, "infCte")
    if inf is None:
        return None
    prot_inf = child(child(root, "protCTe"), "infProt")
    cstat = text_of(prot_inf, "cStat")
    canceled = cstat in ("101", "151", "155")
    chave = (text_of(prot_inf, "chCTe") or inf.get("Id", "").removeprefix("CTe")).strip().upper()
    if len(chave) != 44:
        return None
    ctes_ref: set[str] = set()
    nfes_ref: set[str] = set()
    for e in inf.iter():
        if e.text:
            val = e.text.strip().upper()
            if len(val) == 44 and RE_CHAVE_TEXT.fullmatch(val) and val != chave:
                mod = val[20:22]
                if mod in ("55", "65"):
                    nfes_ref.add(val)
                elif mod in ("57", "64", "67"):
                    ctes_ref.add(val)
    return chave, canceled, ctes_ref, nfes_ref


def _parse_event_links(raw: bytes) -> tuple[str, str, bool, set[str], set[str]] | None:
    """Extrai de evento/cancelamento: (chave_alvo, tipo, cancelado, extra_ctes, extra_nfes)."""
    try:
        root = ET.fromstring(decode_xml(raw))
    except ET.ParseError:
        return None
    tag = local(root.tag)
    extra_ctes: set[str] = set()
    extra_nfes: set[str] = set()

    if tag in ("procCancCTe", "procCancNFe"):
        canc_tag = "cancCTe" if tag == "procCancCTe" else "cancNFe"
        ret_tag = "retCancCTe" if tag == "procCancCTe" else "retCancNFe"
        ch_tag = "chCTe" if tag == "procCancCTe" else "chNFe"
        ch = text_of(child(child(root, canc_tag), "infCanc"), ch_tag).upper()
        cstat = text_of(child(child(root, ret_tag), "infCanc"), "cStat")
        ok = (not cstat) or cstat in ("101", "135", "151", "155")
        if len(ch) == 44:
            return ch, ("cte" if tag == "procCancCTe" else "nfe"), ok, extra_ctes, extra_nfes
        return None

    if tag in ("procEventoCTe", "eventoCTe", "procEventoNFe", "evento"):
        is_cte = tag in ("procEventoCTe", "eventoCTe")
        ev = root if tag in ("eventoCTe", "evento") else any_child(root, ("eventoCTe", "evento"))
        ret = any_child(root, ("retEventoCTe", "retEvento"))
        inf_ev = child(ev, "infEvento")
        if inf_ev is None:
            return None
        ch = text_of(inf_ev, "chCTe" if is_cte else "chNFe").upper()
        if len(ch) != 44:
            return None
        tp_ev = text_of(inf_ev, "tpEvento")
        ret_cstat = text_of(child(ret, "infEvento"), "cStat")
        autorizado = (not ret_cstat) or ret_cstat in ("135", "136", "155")
        det = child(inf_ev, "detEvento")
        if is_cte:
            is_canc = autorizado and (tp_ev == "110111" or child(det, "evCancCTe") is not None)
            for tag_ev, tag_ch in (
                ("evCTeComplementar", "chCTeCompl"),
                ("evCTeRedespacho", "chCTeRedesp"),
                ("evCTeRedespachoInter", "chCTeRedespInter"),
                ("evCTeSubcontratacao", "chCTeSubcon"),
                ("evCTeSubstituido", "chCTeSubstituicao"),
                ("evCTeMultimodal", "chCTeVinculado"),
            ):
                k = text_of(child(det, tag_ev), tag_ch).upper()
                if len(k) == 44 and k != ch:
                    extra_ctes.add(k)
            ce = child(det, "evCECTe")
            for ent in children(ce, "infEntrega"):
                k = text_of(ent, "chNFe").upper()
                if len(k) == 44:
                    extra_nfes.add(k)
        else:
            is_canc = autorizado and (tp_ev in ("110111", "110112"))
            for sub in (child(det, "CTe"), child(det, "MDFe")):
                k = text_of(sub, "chCTe").upper()
                if len(k) == 44:
                    extra_ctes.add(k)
        return ch, ("cte" if is_cte else "nfe"), is_canc, extra_ctes, extra_nfes
    return None


def _parse_nfe_cte_links(raw: bytes) -> tuple[str, bool, set[str]] | None:
    """Extrai de NF-e (apenas quando há indício de refCTe/DFeReferenciado): (chave, canceled, ctes_ref)."""
    if not any(h in raw for h in NFE_REF_HINTS):
        return None
    try:
        root = ET.fromstring(decode_xml(raw))
    except ET.ParseError:
        return None
    tag = local(root.tag)
    if tag not in RAIZES_NFE:
        return None
    nfe_el = root if tag == "NFe" else child(root, "NFe")
    inf = child(nfe_el, "infNFe")
    if inf is None:
        return None
    prot_inf = child(child(root, "protNFe"), "infProt")
    cstat = text_of(prot_inf, "cStat")
    canceled = cstat in ("101", "151", "155")
    chave = (text_of(prot_inf, "chNFe") or inf.get("Id", "").removeprefix("NFe")).strip().upper()
    if len(chave) != 44:
        return None
    ctes_ref: set[str] = set()
    for e in inf.iter():
        if e.text:
            val = e.text.strip().upper()
            if len(val) == 44 and val[20:22] in ("57", "64", "67") and RE_CHAVE_TEXT.fullmatch(val):
                ctes_ref.add(val)
    return (chave, canceled, ctes_ref) if ctes_ref else None


def _scan_zip_task(args: tuple[str | None, list[tuple[str, str, str]]]) -> dict:
    """Worker: lê entradas de 1 ZIP (ou XMLs soltos) para o grafo CT-e."""
    zip_str, entries = args
    ctes: dict[str, tuple[bool, set[str], set[str]]] = {}
    canc_ctes: set[str] = set()
    canc_nfes: set[str] = set()
    ev_cte_links: dict[str, tuple[set[str], set[str]]] = defaultdict(lambda: (set(), set()))
    nfe_to_ctes: dict[str, tuple[bool, set[str]]] = {}

    def handle(kind: str, raw: bytes) -> None:
        if kind == "cte_p":
            res = _parse_cte_refs_and_status(raw)
            if res:
                ch, canc, c_refs, n_refs = res
                ctes[ch] = (canc, c_refs, n_refs)
        elif kind == "nfe_p":
            res = _parse_nfe_cte_links(raw)
            if res:
                ch, canc, c_refs = res
                nfe_to_ctes[ch] = (canc, c_refs)
        elif kind == "ev":
            res = _parse_event_links(raw)
            if res:
                ch, dom, is_canc, ex_c, ex_n = res
                if dom == "cte":
                    if is_canc:
                        canc_ctes.add(ch)
                    if ex_c or ex_n:
                        c_s, n_s = ev_cte_links[ch]
                        c_s.update(ex_c)
                        n_s.update(ex_n)
                else:
                    if is_canc:
                        canc_nfes.add(ch)
                    if ex_c:
                        _, c_s = nfe_to_ctes.setdefault(ch, (False, set()))
                        c_s.update(ex_c)

    if zip_str is None:
        for kind, nome, _ in entries:
            try:
                handle(kind, Path(nome).read_bytes())
            except OSError:
                continue
    else:
        try:
            with zipfile.ZipFile(zip_str) as zf:
                for kind, nome, _ in entries:
                    try:
                        handle(kind, zf.read(nome))
                    except (KeyError, zipfile.BadZipFile):
                        continue
        except zipfile.BadZipFile:
            pass

    return {
        "ctes": ctes,
        "canc_ctes": canc_ctes,
        "canc_nfes": canc_nfes,
        "ev_cte_links": dict(ev_cte_links),
        "nfe_to_ctes": nfe_to_ctes,
    }


class _Dsu:
    def __init__(self, items: list[str]) -> None:
        self.parent = {k: k for k in items}

    def find(self, x: str) -> str:
        root = x
        while self.parent[root] != root:
            root = self.parent[root]
        cur = x
        while cur != root:
            nxt = self.parent[cur]
            self.parent[cur] = root
            cur = nxt
        return root

    def union(self, a: str, b: str) -> None:
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            self.parent[rb] = ra


def construir_grafo_cte(princ: dict[str, Doc], outros: dict[str, list[Doc]]) -> dict[str, dict]:
    """Constrói grafo DSU independente CT-e <-> CT-e e CT-e <-> NF-e a partir dos XMLs."""
    by_zip: dict[str | None, list[tuple[str, str, str]]] = defaultdict(list)
    for k, doc in princ.items():
        zp = str(doc.zip_path) if doc.zip_path else None
        by_zip[zp].append(("cte_p" if doc.tipo == "cte" else "nfe_p", doc.nome, k))
    for k, docs in outros.items():
        for doc in docs:
            if doc.tipo == "cte":
                zp = str(doc.zip_path) if doc.zip_path else None
                by_zip[zp].append(("ev", doc.nome, k))

    ctes: dict[str, tuple[bool, set[str], set[str]]] = {}
    canc_ctes: set[str] = set()
    canc_nfes: set[str] = set()
    ev_cte_links: dict[str, tuple[set[str], set[str]]] = defaultdict(lambda: (set(), set()))
    nfe_to_ctes: dict[str, tuple[bool, set[str]]] = {}

    tasks = list(by_zip.items())
    if len(tasks) <= 1:
        results = [_scan_zip_task(t) for t in tasks]
    else:
        workers = min(len(tasks), os.cpu_count() or 4)
        with ProcessPoolExecutor(max_workers=workers) as pool:
            results = list(pool.map(_scan_zip_task, tasks))

    for res in results:
        ctes.update(res["ctes"])
        canc_ctes.update(res["canc_ctes"])
        canc_nfes.update(res["canc_nfes"])
        for ch, (ec, en) in res["ev_cte_links"].items():
            c_s, n_s = ev_cte_links[ch]
            c_s.update(ec)
            n_s.update(en)
        for ch, (canc, c_refs) in res["nfe_to_ctes"].items():
            prev_canc, prev_refs = nfe_to_ctes.get(ch, (False, set()))
            nfe_to_ctes[ch] = (prev_canc or canc, prev_refs | c_refs)

    for ch, (ec, en) in ev_cte_links.items():
        if ch in ctes:
            canc, c_refs, n_refs = ctes[ch]
            c_refs.update(ec)
            n_refs.update(en)
            ctes[ch] = (canc, c_refs, n_refs)

    valid_ctes = {ch for ch, (canc, _, _) in ctes.items() if not canc and ch not in canc_ctes}

    ref_nfes_in_princ = {
        n
        for ch in valid_ctes
        for n in ctes[ch][2]
        if n in princ and princ[n].tipo == "nfe"
    } | {n for n in nfe_to_ctes if n in princ}

    for n in ref_nfes_in_princ:
        if n in nfe_to_ctes and nfe_to_ctes[n][0]:
            canc_nfes.add(n)
            continue
        try:
            root = ET.fromstring(decode_xml(ler_xml(princ[n])))
            cstat = text_of(child(child(root, "protNFe"), "infProt"), "cStat")
            if cstat in ("101", "151", "155"):
                canc_nfes.add(n)
                continue
        except (ET.ParseError, OSError):
            pass
        for ev_doc in outros.get(n, ()):
            try:
                ev_res = _parse_event_links(ler_xml(ev_doc))
                if ev_res and ev_res[2]:
                    canc_nfes.add(n)
                    break
            except OSError:
                continue

    valid_nfes = {k for k, d in princ.items() if d.tipo == "nfe" and k not in canc_nfes}

    dsu = _Dsu(sorted(valid_ctes))
    for ch in valid_ctes:
        for ref_c in ctes[ch][1]:
            if ref_c in valid_ctes:
                dsu.union(ch, ref_c)

    comp_members: dict[str, set[str]] = defaultdict(set)
    for ch in valid_ctes:
        comp_members[dsu.find(ch)].add(ch)

    comp_valid_nfes: dict[str, set[str]] = defaultdict(set)
    for ch in valid_ctes:
        root_id = dsu.find(ch)
        for n in ctes[ch][2]:
            if n in valid_nfes:
                comp_valid_nfes[root_id].add(n)
    for n, (_, c_refs) in nfe_to_ctes.items():
        if n in valid_nfes:
            for ch in c_refs:
                if ch in valid_ctes:
                    comp_valid_nfes[dsu.find(ch)].add(n)

    grafo: dict[str, dict] = {}
    for ch, (canc, c_refs, n_refs) in ctes.items():
        is_valid = ch in valid_ctes
        if is_valid:
            rid = dsu.find(ch)
            members = comp_members[rid]
            nfes_comp = comp_valid_nfes[rid]
            ctes_exp = (members | c_refs) - {ch}
            nfes_exp = n_refs | nfes_comp
        else:
            ctes_exp = c_refs - {ch}
            nfes_exp = n_refs
        grafo[ch] = {
            "valid": is_valid,
            "direct_ctes": c_refs,
            "direct_nfes": n_refs,
            "expected_ctes": ctes_exp,
            "expected_nfes": nfes_exp,
        }
    return grafo


# ---------- CSV ----------
def ler_csv(path: Path) -> tuple[list[str], list[dict]]:
    raw = path.read_bytes()
    try:
        txt = raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        txt = raw.decode("cp1252", errors="replace")
    lines = txt.splitlines()
    first = lines[0] if lines else ""
    delim = ";" if first.count(";") >= first.count(",") else ","
    r = csv.DictReader(lines, delimiter=delim)
    return list(r.fieldnames or []), list(r)


def achar_col(cols: list[str], palavras: tuple[str, ...]) -> str | None:
    for c in cols:
        n = norm(c)
        if all(p in n for p in palavras):
            return c
    return None


def agrupar_por_chave(cols: list[str], rows: list[dict]) -> dict[str, list[dict]]:
    cc = next((c for c in cols if norm(c).startswith("chave da nota")), None) \
        or next((c for c in cols if "chave" in norm(c)), None)
    if not cc:
        sys.exit("❌ Nenhuma coluna de chave encontrada no CSV.")
    g: dict[str, list[dict]] = defaultdict(list)
    for r in rows:
        g[limpa_chave(r.get(cc)).upper()].append(r)
    return g


# ---------- Extração XML ----------
def extrair_nfe(xml: bytes) -> dict:
    root = ET.fromstring(decode_xml(xml))
    tag = local(root.tag)
    if tag not in RAIZES_NFE:
        raise ValueError(f"raiz inesperada: {tag}")
    nfe_el = root if tag == "NFe" else child(root, "NFe")
    inf = child(nfe_el, "infNFe")
    if inf is None:
        raise ValueError("infNFe ausente")

    ide = child(inf, "ide")
    total = child(inf, "total")
    icms_tot = child(total, "ICMSTot")
    v_nf_txt = text_of(icms_tot, "vNF") or text_of(total, "vNFTot")
    v_nf = float(v_nf_txt.replace(",", ".")) if v_nf_txt else None
    tp_nf = text_of(ide, "tpNF")

    dets = children(inf, "det")
    first_cfop = text_of(child(dets[0], "prod"), "CFOP") if dets else ""
    is_entrada = tp_nf == "0" or (not tp_nf and first_cfop[:1] in ("1", "2", "3"))
    dir_flag = "E" if is_entrada else "S"

    d: dict = {
        "numero": text_of(ide, "nNF"),
        "serie": text_of(ide, "serie"),
        "data": text_of(ide, "dhEmi") or text_of(ide, "dEmi"),
        "vNF": v_nf,
        "raw_tp_nf": child(ide, "tpNF"),
        "raw_total": total,
        "itens": [],
    }

    for det in dets:
        prod = child(det, "prod")
        imp = child(det, "imposto")
        icms = child(imp, "ICMS")
        icms_sub = next(iter(icms), None) if icms is not None else None
        ipis = children(imp, "IPI")
        ii = child(imp, "II")
        pis = child(imp, "PIS")
        pis_sub = any_child(pis, ("PISAliq", "PISQtde", "PISNT", "PISOutr"))
        pis_st = child(imp, "PISST")
        cofins = child(imp, "COFINS")
        cof_sub = any_child(cofins, ("COFINSAliq", "COFINSQtde", "COFINSNT", "COFINSOutr"))
        cof_st = child(imp, "COFINSST")
        imp_devol = child(det, "impostoDevol")
        ipi_devol = child(imp_devol, "IPI")

        v_prod = float_of(prod, "vProd")
        v_desc = float_of(prod, "vDesc")
        v_frete = float_of(prod, "vFrete")
        v_seg = float_of(prod, "vSeg")
        v_outro = float_of(prod, "vOutro")
        ipi_vals = [float_of(child(i, "IPITrib"), "vIPI") for i in ipis if child(i, "IPITrib") is not None]
        v_ipi = sum(ipi_vals)
        v_ipi_txt = f"{v_ipi:.2f}" if ipi_vals else ""
        v_ii = float_of(ii, "vII")
        v_ipi_devol = float_of(ipi_devol, "vIPIDevol")

        v_icms_st = float_of(icms_sub, "vICMSST")
        v_icms_mono_reten = float_of(icms_sub, "vICMSMonoReten")
        v_fcp_st = float_of(icms_sub, "vFCPST")
        v_icms_deson = float_of(icms_sub, "vICMSDeson") if text_of(icms_sub, "indDeduzDeson") == "1" else 0.0
        v_pis_st = float_of(pis_st, "vPIS") if text_of(pis_st, "indSomaPISST") == "1" else 0.0
        v_cof_st = float_of(cof_st, "vCOFINS") if text_of(cof_st, "indSomaCOFINSST") == "1" else 0.0

        ind_tot_zero = text_of(prod, "indTot") == "0"
        fat_dir = text_of(child(prod, "veicProd"), "tpOp") == "2"
        st_parcela = 0.0 if fat_dir else (v_icms_st + v_icms_mono_reten + v_fcp_st)
        v_prod_ef = 0.0 if ind_tot_zero else v_prod
        v_vb01 = round(
            v_prod_ef - v_desc - v_icms_deson + st_parcela
            + v_frete + v_seg + v_outro + v_ii + v_ipi + v_ipi_devol
            + v_pis_st + v_cof_st,
            2,
        )
        v_item_xml = text_of(det, "vItem")
        v_legal = round(float(v_item_xml.replace(",", ".")), 2) if v_item_xml else v_vb01

        pis_cst = text_of(pis_sub, "CST")
        cof_cst = text_of(cof_sub, "CST")
        it = {
            "n": det.get("nItem", "").strip(),
            "descricao": text_of(prod, "xProd"),
            "ncm": text_of(prod, "NCM"),
            "cfop": text_of(prod, "CFOP"),
            "v_prod": v_prod,
            "v_legal": v_legal,
            "valor": f"{v_legal:.2f}",
            "desconto": text_of(prod, "vDesc"),
            "ICMS_vBC": text_of(icms_sub, "vBC"),
            "ICMS_pICMS": text_of(icms_sub, "pICMS"),
            "ICMS_vICMS": text_of(icms_sub, "vICMS") or text_of(icms_sub, "vICMSMono"),
            "PIS_CST": f"{pis_cst}|{dir_flag}" if pis_cst else "",
            "PIS_vPIS": text_of(pis_sub, "vPIS"),
            "COFINS_CST": f"{cof_cst}|{dir_flag}" if cof_cst else "",
            "COFINS_vCOFINS": text_of(cof_sub, "vCOFINS"),
            "IPI_vIPI": v_ipi_txt,
            "_raw_det": det,
        }
        d["itens"].append(it)

    multi = len(d["itens"]) > 1
    if v_nf is not None and d["itens"]:
        if not multi:
            d["itens"][0]["valor"] = f"{v_nf:.2f}"
        else:
            soma_legais = sum(it["v_legal"] for it in d["itens"])
            soma_prod = sum(it["v_prod"] for it in d["itens"])
            for it in d["itens"]:
                if soma_legais > 0.0:
                    val = it["v_legal"] if abs(soma_legais - v_nf) <= 0.02 else round(it["v_legal"] * (v_nf / soma_legais), 2)
                elif soma_prod > 0.0:
                    val = round(it["v_prod"] * (v_nf / soma_prod), 2)
                else:
                    val = v_nf
                it["valor"] = f"{val:.2f}"

    return d


def extrair_cte(xml: bytes) -> dict:
    root = ET.fromstring(decode_xml(xml))
    tag = local(root.tag)
    if tag not in RAIZES_CTE:
        raise ValueError(f"raiz inesperada: {tag}")
    cte_el = root if tag in ("CTe", "GTVe", "CTeSimp", "CTeOS") else any_child(
        root, ("CTe", "GTVe", "CTeSimp", "CTeOS")
    )
    inf = child(cte_el, "infCte")
    if inf is None:
        raise ValueError("infCte ausente")

    ide = child(inf, "ide")
    emit = child(inf, "emit")
    dest = child(inf, "dest")
    vp = child(inf, "vPrest")
    tot = child(inf, "total")
    imp = child(inf, "imp")
    icms = child(imp, "ICMS")
    icms_sub = next(iter(icms), None) if icms is not None else None
    prot_ch = text_of(child(child(root, "protCTe"), "infProt"), "chCTe")

    v_total = text_of(vp, "vTPrest") or text_of(tot, "vTPrest")
    if not v_total:
        det_gtv = child(inf, "detGTV")
        especies = children(det_gtv, "infEspecie")
        if especies:
            v_total = f"{sum(float_of(sp, 'vEspecie') for sp in especies):.2f}"

    chave_xml = (prot_ch or inf.get("Id", "").removeprefix("CTe")).strip().upper()
    chaves_nfe: dict[str, str] = {}
    chaves_cte: dict[str, str] = {}
    def _walk_refs(el: ET.Element, stack: list[str]) -> None:
        if el.text:
            val = el.text.strip().upper()
            if len(val) == 44 and RE_CHAVE_TEXT.fullmatch(val) and val != chave_xml:
                mod = val[20:22]
                origem = "/".join(stack)
                if mod in ("55", "65"):
                    chaves_nfe.setdefault(val, origem)
                elif mod in ("57", "64", "67"):
                    chaves_cte.setdefault(val, origem)
        for ch in el:
            _walk_refs(ch, [*stack, local(ch.tag)])

    _walk_refs(inf, [local(inf.tag)])

    return {
        "numero": text_of(ide, "nCT"),
        "serie": text_of(ide, "serie"),
        "data": text_of(ide, "dhEmi") or text_of(ide, "dEmi"),
        "emit_cnpj": text_of(emit, "CNPJ") or text_of(emit, "CPF"),
        "dest_cnpj": text_of(dest, "CNPJ") or text_of(dest, "CPF"),
        "uf_ini": text_of(ide, "UFIni"),
        "mun_ini": text_of(ide, "xMunIni"),
        "uf_fim": text_of(ide, "UFFim"),
        "mun_fim": text_of(ide, "xMunFim"),
        "cfop": text_of(ide, "CFOP"),
        "valor_total": v_total,
        "ICMS_vBC": text_of(icms_sub, "vBC") or text_of(icms_sub, "vBCOutraUF"),
        "ICMS_pICMS": text_of(icms_sub, "pICMS") or text_of(icms_sub, "pICMSOutraUF"),
        "ICMS_vICMS": text_of(icms_sub, "vICMS") or text_of(icms_sub, "vICMSOutraUF"),
        "chave_xml": chave_xml,
        "chaves_nfe": chaves_nfe,
        "chaves_cte": chaves_cte,
        "raw_blocks": {
            "ide": ide,
            "emit": emit,
            "dest": dest,
            "vPrest": vp if vp is not None else tot,
            "imp": imp,
            "infCte": inf,
        },
    }


# ---------- Impressão ----------
def fmt_xml(tipo: str, x: str) -> str:
    if tipo == "cst":
        cod = x.partition("|")[0].strip().zfill(2) if x.partition("|")[0].strip().isdigit() else ""
        if cod in CST_PIS_COFINS:
            return f"{cod} ({CST_PIS_COFINS[cod][0]})"
    return x or "∅"


def linha(
    rot: str,
    tipo: str,
    x: str,
    c: str | None,
    col: str | None = None,
    collapse_spaces: bool = False,
    strict_spaces: bool = False,
    only_diff: bool = False,
    sink: list[str] | None = None,
) -> bool:
    """Registra 'rótulo: CSV=... | XML=... status'. Retorna True se divergente."""
    emit = sink.append if sink is not None else print
    xs = fmt_xml(tipo, x)
    if c is None:
        if not only_diff:
            emit(f"    {rot:12}: CSV=— (coluna não localizada) | XML={xs}")
        return False
    r, nota = comparar(tipo, x, c, collapse_spaces=collapse_spaces, strict_spaces=strict_spaces)
    is_diff = r is False
    if only_diff and not is_diff:
        return False
    st = f"✅{nota}" if r is True else "❌ DIVERGENTE" if is_diff else "ℹ️ conferir manualmente"
    emit(f"    {rot:12}: CSV={c or '∅'} | XML={xs} {st}")
    if col:
        emit(f"                  ↳ coluna CSV: {col}")
    return is_diff


# ---------- Auditorias ----------
def auditar_nfe(
    chave: str,
    doc: Doc,
    rows: list[dict],
    cols: list[str],
    collapse_spaces: bool = False,
    strict_spaces: bool = False,
    so_divergentes: bool = False,
) -> int:
    x = extrair_nfe(ler_xml(doc))
    loc = f"{doc.zip_path} :: {doc.nome}" if (so_divergentes and doc.zip_path) else (f"{doc.zip_path.name} :: {doc.nome}" if doc.zip_path else doc.nome)
    out: list[str] = [
        f"\n{'=' * 80}\nNFe {chave}\nXML: {loc}\n{'=' * 80}",
        f"Número: {x['numero']} | Série: {x['serie']} | Data: {x['data'][:10]} | Itens XML: {len(x['itens'])}",
    ]
    c_item = achar_col(cols, COL_ITEM)
    if not c_item:
        out.append("❌ Coluna de número do item não encontrada no CSV.")
        print("\n".join(out))
        return 1
    colmap = {rot: achar_col(cols, kw) for rot, _, _, kw in NFE_CAMPOS}
    c_val_tot = achar_col(cols, COL_VALOR_TOTAL)
    c_val_prop = achar_col(cols, COL_VALOR_PROP)
    csv_item = {limpa(r.get(c_item)): r for r in rows}
    div = 0
    multi = len(x["itens"]) > 1
    show_total_xml = False

    if multi and x["vNF"] is not None:
        r0 = csv_item.get("0")
        if r0:
            item0_buf: list[str] = []
            item0_div = 0
            if c_val_tot:
                item0_div += linha("valor_total", "num", f"{x['vNF']:.2f}", limpa(r0.get(c_val_tot)), col=c_val_tot if so_divergentes else None, only_diff=so_divergentes, sink=item0_buf)
            if c_val_prop:
                item0_div += linha("valor_prop", "num", "0.00", limpa(r0.get(c_val_prop)), col=c_val_prop if so_divergentes else None, only_diff=so_divergentes, sink=item0_buf)
            div += item0_div
            if item0_div:
                show_total_xml = True
            if not so_divergentes or item0_div:
                out.append("\n  Item 0 (totalizador)")
                out.extend(item0_buf)

    for it in x["itens"]:
        item_buf: list[str] = []
        item_div = 0
        r = csv_item.get(it["n"])
        if not r:
            item_buf.append("    ⚠️ NÃO encontrado no CSV.")
            item_div = 1
        else:
            val_div = False
            if not multi and x["vNF"] is not None and c_val_tot:
                d_tot = linha("valor_total", "num", f"{x['vNF']:.2f}", limpa(r.get(c_val_tot)), col=c_val_tot if so_divergentes else None, only_diff=so_divergentes, sink=item_buf)
                item_div += d_tot
                val_div = val_div or d_tot
            for rot, xk, tipo, _ in NFE_CAMPOS:
                col = colmap[rot]
                c = None if col is None else limpa(r.get(col))
                d_field = linha(rot, tipo, it.get(xk, ""), c, col=col if so_divergentes else None, collapse_spaces=collapse_spaces, strict_spaces=strict_spaces, only_diff=so_divergentes, sink=item_buf)
                item_div += d_field
                if d_field and rot == "valor":
                    val_div = True
            if val_div:
                show_total_xml = True
        div += item_div
        if not so_divergentes or item_div:
            out.append(f"\n  Item {it['n']}")
            out.extend(item_buf)
            if so_divergentes and item_div:
                xml_txt = _pretty_xml(it.get("_raw_det"))
                if xml_txt:
                    out.append("    --- Tags XML do item (fonte da verdade) ---")
                    out.extend(f"    {ln}" for ln in xml_txt.splitlines())

    nums_xml = {i["n"] for i in x["itens"]} | ({"0"} if multi else set())
    for n, r in csv_item.items():
        if n not in nums_xml:
            dc = colmap["descricao"]
            out.append(f"\n  📋 Só no CSV — Item {n}: {limpa(r.get(dc)) if dc else ''}")
            div += 1 if so_divergentes else 0

    if so_divergentes and show_total_xml and x.get("raw_total") is not None:
        out.append("\n  --- Tags XML de <total> / <ide/tpNF> ---")
        if x.get("raw_tp_nf") is not None:
            out.append("  " + _pretty_xml(x["raw_tp_nf"]).strip())
        out.extend(f"  {ln}" for ln in _pretty_xml(x["raw_total"]).splitlines())

    out.append(f"\n  Resultado: {'✅ sem divergências' if not div else f'❌ {div} divergência(s)'}")
    if not so_divergentes or div:
        print("\n".join(out))
    return int(div > 0)


def auditar_cte(
    chave: str,
    doc: Doc,
    rows: list[dict],
    cols: list[str],
    grafo: dict[str, dict] | None,
    collapse_spaces: bool = False,
    strict_spaces: bool = False,
    so_divergentes: bool = False,
) -> int:
    x = extrair_cte(ler_xml(doc))
    loc = f"{doc.zip_path} :: {doc.nome}" if (so_divergentes and doc.zip_path) else (f"{doc.zip_path.name} :: {doc.nome}" if doc.zip_path else doc.nome)
    g = grafo.get(chave) if grafo else None
    g_info = f" | Grafo DSU: {len(g['expected_nfes'])} NFes + {len(g['expected_ctes'])} CTes" if g else ""
    out: list[str] = [
        f"\n{'=' * 80}\nCTe {chave}\nXML: {loc}\n{'=' * 80}",
        f"Série: {x.get('serie', '')} | {x.get('mun_ini', '')}/{x.get('uf_ini', '')} → {x.get('mun_fim', '')}/{x.get('uf_fim', '')} | Diretas XML: {len(x['chaves_nfe'])} NFes, {len(x['chaves_cte'])} CTes{g_info}",
    ]
    if not rows:
        out.append("⚠️ Chave não encontrada no CSV.")
        print("\n".join(out))
        return 1
    if len(rows) > 1 and not so_divergentes:
        out.append(f"ℹ️ {len(rows)} linhas no CSV para esta chave; usando a primeira.")
    row = rows[0]
    div = 0
    bad_blocks: set[str] = set()
    block_map = {
        "numero": "ide", "data": "ide", "uf_ini": "ide", "mun_ini": "ide",
        "uf_fim": "ide", "mun_fim": "ide", "cfop": "ide",
        "emit_cnpj": "emit", "dest_cnpj": "dest", "valor_total": "vPrest",
        "icms_bc": "imp", "icms_aliq": "imp", "icms_valor": "imp",
    }
    for rot, xk, tipo, kw in CTE_CAMPOS:
        col = achar_col(cols, kw)
        d_f = linha(rot, tipo, x.get(xk, ""), None if col is None else limpa(row.get(col)), col=col if so_divergentes else None, collapse_spaces=collapse_spaces, strict_spaces=strict_spaces, only_diff=so_divergentes, sink=out)
        div += d_f
        if d_f and rot in block_map:
            bad_blocks.add(block_map[rot])

    col_chave = achar_col(cols, ("chave da nota fiscal eletronica",))
    csv_chave = limpa_chave(row.get(col_chave)).upper() if col_chave else None
    div += linha("chave_nfe", "exato", x["chave_xml"] or chave, csv_chave, col_chave, only_diff=so_divergentes, sink=out)

    col_ref = achar_col(cols, ("inf. nfe", "chave de acesso"))
    if col_ref:
        raw_ref = limpa(row.get(col_ref))
        nfe_exp = g["expected_nfes"] if g else set(x["chaves_nfe"])
        cte_exp = g["expected_ctes"] if g else set(x["chaves_cte"])
        full_exp = nfe_exp | cte_exp
        if raw_ref == "*DIVERSOS*":
            ok = len(nfe_exp) >= 2
            if not so_divergentes or not ok:
                out.append(f"    {'chaves_acesso':12}: CSV=*DIVERSOS* | Grafo/XML={len(nfe_exp)} NFes {'✅' if ok else '❌ DIVERGENTE'}")
            div += not ok
        else:
            csv_set = {k.upper() for k in re.split(r"[,\s;]+", raw_ref) if k}
            if g is not None:
                ok = (csv_set == full_exp) or (csv_set == nfe_exp)
                alvo = nfe_exp if (csv_set == nfe_exp) else full_exp
            else:
                ok = (csv_set == set(x["chaves_nfe"])) or (csv_set == full_exp) or full_exp.issubset(csv_set)
                alvo = full_exp
            if ok:
                if not so_divergentes:
                    out.append(f"    {'chaves_acesso':12}: CSV={len(csv_set)} chaves | Grafo/XML={len(nfe_exp)} NFes + {len(cte_exp)} CTes ✅")
            else:
                out.append(f"    {'chaves_acesso':12}: CSV={len(csv_set)} chaves | Esperado={len(alvo)} chaves ❌ DIVERGENTE")
                out.append(f"                  ↳ coluna CSV: {col_ref}")
                for k in sorted(alvo ^ csv_set):
                    lado = "só XML/Grafo" if k in alvo else "só CSV"
                    tag = x["chaves_nfe"].get(k) or x["chaves_cte"].get(k) or ("grafo DSU" if k in alvo else "—")
                    mod = MODELO.get(k[20:22], k[20:22]).upper()
                    out.append(f"        {lado}: {k} (modelo {mod}, origem: {tag})")
                div += 1
    if so_divergentes and div and bad_blocks:
        blocks = x.get("raw_blocks") or {}
        for bname in [b for b in ("ide", "emit", "dest", "vPrest", "imp") if b in bad_blocks]:
            xml_txt = _pretty_xml(blocks.get(bname))
            if xml_txt:
                out.append(f"\n  --- Tags XML de <{bname}> (fonte da verdade) ---")
                out.extend(f"  {ln}" for ln in xml_txt.splitlines())
    out.append(f"\n  Resultado: {'✅ sem divergências' if not div else f'❌ {div} divergência(s)'}")
    if not so_divergentes or div:
        print("\n".join(out))
    return int(div > 0)


def auditar_cancelado(chave: str, docs: list[Doc], rows: list[dict], cols: list[str]) -> int:
    loc = f"{docs[0].zip_path.name} :: {docs[0].nome}" if docs[0].zip_path else docs[0].nome
    print(f"\n{'=' * 80}\n{docs[0].tipo.upper()} {chave}\nXML: {loc}\n{'=' * 80}")
    col = achar_col(cols, ("cancelada",))
    val = limpa(rows[0].get(col)) if rows and col else "?"
    ok = norm(val) in ("sim", "s", "true")
    print(f"  Só existe XML de cancelamento/evento ({len(docs)} arq.). CSV 'Cancelada' = {val} "
          f"{'✅ consistente' if ok else '❌ INCONSISTENTE'}")
    return int(not ok)


def auditar(chave, princ, outros, grupos, cols, grafo, collapse_spaces=False, strict_spaces=False, so_divergentes=False) -> int:
    rows = grupos.get(chave, [])
    if chave in princ:
        doc = princ[chave]
        try:
            if doc.tipo == "nfe":
                return auditar_nfe(chave, doc, rows, cols, collapse_spaces=collapse_spaces, strict_spaces=strict_spaces, so_divergentes=so_divergentes)
            return auditar_cte(chave, doc, rows, cols, grafo, collapse_spaces=collapse_spaces, strict_spaces=strict_spaces, so_divergentes=so_divergentes)
        except (ET.ParseError, ValueError) as e:
            print(f"❌ {chave}: XML inválido ({e})")
            return 1
    if chave in outros:
        return auditar_cancelado(chave, outros[chave], rows, cols)
    print(f"❌ {chave}: XML não encontrado nos ZIPs/XMLs.")
    return 1


# ---------- Seleção aleatória ----------
def selecionar(grupos, cols, princ, n, seed, tipo, min_itens) -> list[str]:
    c_item = achar_col(cols, COL_ITEM)
    cand = []
    for chave, rows in grupos.items():
        if len(chave) != 44 or chave not in princ:
            continue
        t = tipo_da_chave(chave)
        if tipo and t != tipo:
            continue
        if min_itens and t == "nfe":
            qtd = sum(1 for r in rows if limpa(r.get(c_item or "")) not in ("", "0"))
            if qtd < min_itens:
                continue
        cand.append(chave)
    cand.sort()
    return random.Random(seed).sample(cand, min(n, len(cand)))


def main() -> None:
    p = argparse.ArgumentParser(
        description="Audita chaves NFe/CTe comparando o XML (dentro dos ZIPs) com o CSV.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="""\
exemplos:
  # uma chave (NFe ou CTe; o tipo vem do modelo da chave)
  %(prog)s 35240647960950012057550020001270621082121017 documentos_fiscais-nfes.csv
  %(prog)s 35240300233065000187570520004731931004731930 documentos_fiscais-ctes.csv

  # 5 chaves aleatórias, reproduzíveis com a mesma semente
  %(prog)s -n 5 -s 42 documentos_fiscais-nfes.csv
  %(prog)s -n 5 -s 42 documentos_fiscais-ctes.csv

  # NFes sorteadas com no mínimo 3 itens
  %(prog)s -n 10 -s 7 -z 3 documentos_fiscais-nfes.csv

  # CSV gerado com read-xml --collapse-spaces (exibe só itens conflitantes e tags XML)
  %(prog)s --collapse-spaces -c -n 200 -s 12345 -z 20 documentos_fiscais-nfes.csv
  %(prog)s -c -n 30 -s 1973 documentos_fiscais-ctes.csv

  # ZIPs/XMLs em pastas ou arquivos específicos (pode repetir -d)
  %(prog)s -d DocsFiscais-NFe -d DocsFiscais-CTe CHAVE documentos_fiscais-nfes.csv
  %(prog)s -d Solicitacao_86869394_1.zip CHAVE documentos_fiscais-nfes.csv

  # CT-e sem construir o grafo DSU (compara apenas chaves literais do próprio XML)
  %(prog)s --sem-grafo CHAVE documentos_fiscais-ctes.csv

  # sem -d, procura *.zip e *.xml recursivamente a partir do diretório atual (ou de -b)

código de saída: 0 = sem divergências; 1 = divergência ou erro.
""",
    )
    p.add_argument("args", nargs="+", metavar="[CHAVE] CSV",
                   help="chave de 44 caracteres (omitir com -n) e caminho do CSV")
    p.add_argument("-n", type=int, metavar="N", help="auditar N chaves aleatórias")
    p.add_argument("-s", "--seed", type=int, default=0, help="semente do sorteio (padrão 0)")
    p.add_argument("-z", "--min-itens", type=int, default=0, metavar="Z",
                   help="NFe: só sortear notas com ao menos Z itens")
    p.add_argument("-t", "--tipo", choices=["nfe", "cte"],
                   help="filtra o tipo no modo -n (padrão: deduzido do nome do CSV)")
    p.add_argument("-d", "--dir", action="append", type=Path, metavar="DIR",
                   help="pasta com ZIPs/XMLs, busca recursiva; pode repetir (padrão: --base)")
    p.add_argument("-b", "--base", type=Path, default=Path.cwd(),
                   help="pasta de busca quando -d não é usado (padrão: diretório atual)")
    p.add_argument("--sem-grafo", action="store_true",
                   help="CT-e: não constrói o grafo DSU completo (compara só as chaves do próprio XML)")
    p.add_argument("--collapse-spaces", action="store_true",
                   help="aceita colapso de múltiplos espaços (CSV gerado com read-xml --collapse-spaces)")
    p.add_argument("--strict-spaces", action="store_true",
                   help="exige correspondência exata de múltiplos espaços consecutivos")
    p.add_argument("-c", "--conflitantes", action="store_true",
                   help="exibe apenas documentos e itens conflitantes com suas tags XML")
    a = p.parse_args()

    if a.n:
        if len(a.args) != 1:
            p.error("com -n informe apenas o CSV")
        csv_path, chave = Path(a.args[0]), None
    else:
        if len(a.args) != 2:
            p.error("informe CHAVE e CSV")
        chave, csv_path = valida_chave(a.args[0]), Path(a.args[1])
    if not csv_path.exists():
        sys.exit(f"❌ CSV não encontrado: {csv_path}")

    cols, rows = ler_csv(csv_path)
    grupos = agrupar_por_chave(cols, rows)
    print("🔎 Indexando ZIPs/XMLs...")
    princ, outros = indexar_zips(a.dir or [a.base])

    if chave:
        chaves = [chave]
    else:
        if a.tipo is None:
            nome = csv_path.name.lower()
            a.tipo = "cte" if "cte" in nome else "nfe" if "nfe" in nome else None
        chaves = selecionar(grupos, cols, princ, a.n, a.seed, a.tipo, a.min_itens)
        print(f"🎲 {len(chaves)} chave(s) (seed={a.seed}, tipo={a.tipo}, min_itens={a.min_itens})")

    precisa_grafo = (not a.sem_grafo) and any(
        (k in princ and princ[k].tipo == "cte") or tipo_da_chave(k) == "cte" for k in chaves
    )
    grafo = None
    if precisa_grafo:
        print("🕸️  Construindo grafo DSU independente (XMLs dos ZIPs/soltos)...")
        grafo = construir_grafo_cte(princ, outros)
        print(f"   {len(grafo)} CT-e(s) indexados no grafo.")

    total = sum(
        auditar(k, princ, outros, grupos, cols, grafo, collapse_spaces=a.collapse_spaces, strict_spaces=a.strict_spaces, so_divergentes=a.conflitantes)
        for k in chaves
    )
    if len(chaves) > 1:
        print(f"\n{'#' * 80}\nResumo: {len(chaves)} auditadas, {total} com divergência.")
    sys.exit(1 if total else 0)


if __name__ == "__main__":
    main()
