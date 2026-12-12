#!/usr/bin/env python3
r"""
verificar-chave.py — Auditoria tripla: XML original (fonte da verdade) vs ContÁgil vs read-xml.

Suporta CT-e (incl. GTV-e/Simplificado/OS) e NF-e/NFC-e com rateio por item (VB01-10/W16-10).

Uso:
  verificar-chave.py --receita DadosAdicionais-NFe.csv --gerado documentos_fiscais-nfes.csv -n 20
  verificar-chave.py --receita DadosAdicionais-CTe.csv --gerado documentos_fiscais-ctes.csv -n 30 --seed 1973
  verificar-chave.py CHAVE1 CHAVE2 --receita ... --gerado ...

Regra NF-e (amostragem estratificada): filtra >= 2 itens (fallback 1 item se não houver),
ordena por nº de itens decrescente, seleciona `--porcentagem` (padrão 20%) das vagas
no topo (priorizando emitentes distintos) e completa o restante aleatoriamente (--seed)
dentre as demais NF-es elegíveis.

Desempenho: índice chave->entrada pelo diretório central dos .zip (sem descompressão).
Aceita CSV em formato nativo (1234.56) e brasileiro (1.234,56).
"""
import argparse, csv, random, re, sys, zipfile
import xml.etree.ElementTree as ET
from collections import defaultdict
from pathlib import Path

csv.field_size_limit(min(sys.maxsize, 2**31 - 1))
ND = "<N/D>"
KEY_COL = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)"
ITEM_COL = "Número do Item : NF Item (Todos)"
RE44 = re.compile(r"([0-9A-Za-z]{44})")
RE_QUOTE = re.compile(r"^'([0-9A-Za-z]{44})'$")
ROOT = Path(__file__).resolve().parent.parent
TOMA = {"0": "Remetente", "1": "Expedidor", "2": "Recebedor", "3": "Destinatário", "4": "Outros"}
COMP = " : ConhecimentoValoresPrestacaoServico-Componentes"
INFO = " : ConhecimentoInformacaoNFe"


def local(t): return t.rsplit("}", 1)[-1]
def child(el, n):
    if el is None: return None
    for c in el:
        if local(c.tag) == n: return c
    return None
def children(el, n):
    return [] if el is None else [c for c in el if local(c.tag) == n]
def any_child(el, names):
    for n in names:
        c = child(el, n)
        if c is not None: return c
    return None
def text(el, n):
    c = child(el, n)
    return (c.text or "").strip() if c is not None and c.text else ""
def num(el, n):
    try: return float(text(el, n).replace(",", "."))
    except ValueError: return 0.0
def first(*vals):
    for v in vals:
        if v: return v
    return ""


def as_num(s):
    s = (s or "").strip()
    if not s or s in (ND, "*DIVERSOS*"): return None
    t = s.replace(".", "").replace(",", ".") if "," in s else s
    try: return float(t)
    except ValueError: return None


def decode(raw):
    if raw.startswith(b"\xef\xbb\xbf"): raw = raw[3:]
    head = raw[:256].decode("ascii", errors="ignore")
    m = re.search(r'encoding=["\']([^"\']+)["\']', head, re.I)
    try: return raw.decode(m.group(1) if m else "utf-8")
    except (LookupError, UnicodeDecodeError): return raw.decode("cp1252", errors="replace")


def load_table(rel, digits):
    """Lê tabela oficial do projeto (fonte única), preservando zeros à esquerda (ex.: NCM cap. 01-09)."""
    p = ROOT / rel
    if not p.exists(): return {}
    pat = re.compile(r'\(\s*(\d{1,%d})\s*,\s*"((?:[^"\\]|\\.)*)"\s*,?\s*\)' % digits, re.S)
    return {m.group(1).zfill(digits): re.sub(r"\\(.)", r"\1", m.group(2))
            for m in pat.finditer(p.read_text(encoding="utf-8"))}

CFOP_TAB = load_table("src/export/cfop.rs", 4)
NCM_TAB = load_table("src/export/ncm.rs", 8)


def build_index(zip_dir):
    idx = {}
    for p in Path(zip_dir).rglob("*.xml"):
        if "evento" in p.name.lower(): continue
        m = RE44.search(p.name)
        if m: idx.setdefault(m.group(1).upper(), (str(p), None, str(p)))
    for zp in Path(zip_dir).rglob("*.zip"):
        try:
            with zipfile.ZipFile(zp) as z:
                for info in z.infolist():
                    if info.is_dir() or not info.filename.lower().endswith(".xml"): continue
                    if "evento" in info.filename.lower(): continue
                    m = RE44.search(info.filename)
                    if m:
                        idx.setdefault(m.group(1).upper(),
                                       (f"{zp}::{info.filename}", zp, info.filename))
        except zipfile.BadZipFile:
            continue
    return idx


def read_entry(ent):
    label, zp, name = ent
    if zp is None: return Path(name).read_bytes()
    with zipfile.ZipFile(zp) as z: return z.read(name)


def own_key(root):
    for prot, ch in (("protCTe", "chCTe"), ("protNFe", "chNFe")):
        k = text(child(child(root, prot), "infProt"), ch)
        if k: return k.strip().upper()
    tag = local(root.tag)
    for doc in ("CTe", "NFe", "GTVe", "CTeSimp", "CTeOS"):
        d = root if tag == doc else child(root, doc)
        if d is not None:
            e = child(d, "infCte") or child(d, "infNFe")
            if e is not None:
                a = e.attrib.get("Id", "")
                if a.upper().startswith(("CTE", "NFE")): return a[3:].strip().upper()
    return ""


def load_csv(path):
    raw = Path(path).read_bytes()
    try: txt = raw.decode("utf-8-sig")
    except UnicodeDecodeError: txt = raw.decode("cp1252", errors="replace")
    lines = txt.splitlines()
    d = ";" if lines[0].count(";") >= lines[0].count(",") else ","
    out = defaultdict(dict)
    for row in csv.DictReader(lines, delimiter=d):
        rk = (row.get(KEY_COL) or "").strip()
        m = RE_QUOTE.match(rk)
        k = (m.group(1) if m else rk).upper()
        if len(k) == 44:
            out[k][(row.get(ITEM_COL) or "").strip()] = row
    return out


def fmt_doc(inf, prot_cstat, doc_tipo, modelo_desc):
    """Campos cadastrais comuns a CTe e NFe."""
    emit = child(inf, "emit")
    crt = text(emit, "CRT")
    ide = child(inf, "ide")
    dh = first(text(ide, "dhEmi"), text(ide, "dEmi"))
    dia = f"{dh[8:10]}/{dh[5:7]}/{dh[0:4]}" if len(dh) >= 10 else ND
    canc = "Sim" if prot_cstat in ("101", "151", "155") else "Não"
    return {
        "CRT : NF (Todos)": (text(emit, "CRT") or ND, "num"),
        "CNPJ do Contribuinte : NF Item (Todos)":
            (first(text(emit, "CNPJ"), text(emit, "CPF"), ND), "doc"),
        "Nome do Contribuinte : NF Item (Todos)": (first(text(emit, "xNome"), ND), "txt"),
        "Dia da Emissão : NF Item (Todos)": (dia, "txt"),
        "Cancelada : NF (Todos)": (canc, "txt"),
        "Registro de Origem do Item : NF Item (Todos)": (doc_tipo, "txt"),
        "Modelo - Descrição : NF Item (Todos)": (modelo_desc, "txt"),
        "Descrição da Natureza da Operação : NF Item (Todos)":
            (first(text(ide, "natOp"), ND), "txt"),
    }


def extract_cte(root):
    tag = local(root.tag)
    doc = root if tag in ("CTe", "GTVe", "CTeSimp", "CTeOS") else any_child(
        root, ("CTe", "GTVe", "CTeSimp", "CTeOS"))
    inf = child(doc, "infCte")
    ide = child(inf, "ide")
    emit = child(inf, "emit")
    rem, dest = child(inf, "rem"), child(inf, "dest")
    compl = child(inf, "compl")
    vp = child(inf, "vPrest")
    total = num(vp, "vTPrest") or num(child(inf, "total"), "vTPrest")
    imp = child(inf, "imp")
    icms = child(imp, "ICMS")
    sub = next(iter(icms), None) if icms is not None else None
    bc = num(sub, "vBC") or num(sub, "vBCOutraUF")
    aliq = (num(sub, "pICMS") or num(sub, "pICMSOutraUF")) / 100.0
    vicms = num(sub, "vICMS") or num(sub, "vICMSOutraUF")
    vst = num(sub, "vICMSSTRet")
    cfop = text(ide, "CFOP")
    toma_el = any_child(ide, ("toma4", "toma04", "tomaTerceiro", "toma3", "toma03"))
    cod = first(text(toma_el, "toma"), text(ide, "toma"))
    toma4 = any_child(ide, ("toma4", "toma04", "tomaTerceiro"))
    if toma4 is None: toma4 = child(inf, "toma")
    outro = (text(toma4, "CNPJ") or text(toma4, "CPF")) if cod == "4" else ""
    papel = TOMA.get(cod, ND)
    rem_doc = first(text(rem, "CNPJ"), text(rem, "CPF"), ND)
    rem_mun = first(text(child(rem, "enderReme"), "xMun"), ND)
    dest_doc = first(text(dest, "CNPJ"), text(dest, "CPF"), ND)
    loc = child(dest, "locEnt")
    if loc is None: loc = child(compl, "Entrega")
    prot = text(child(child(root, "protCTe"), "infProt"), "cStat")
    modelo = {"GTVe": "Guia de Transporte de Valores Eletrônica GTV-e",
              "CTeSimp": "Conhecimento de Transporte Eletrônico Simplificado CT-e",
              "CTeOS": "Conhecimento de Transporte Eletrônico para Outros Serviços CT-e OS"
              }.get(local(doc.tag), "Conhecimento de Transporte Eletrônico CT-e")
    docf = fmt_doc(inf, prot, local(doc.tag), modelo)
    part = {"0": rem, "1": child(inf, "exped"), "2": child(inf, "receb"),
            "3": dest}.get(cod, toma4)
    docf["CPF/CNPJ do Participante : NF (Todos)"] = (
        first(text(part, "CNPJ"), text(part, "CPF"), ND), "doc")
    docf["Nome do Participante : NF (Todos)"] = (first(text(part, "xNome"), ND), "txt")
    docf["Número da Nota : NF Item (Todos)"] = (text(ide, "nCT") or ND, "num")
    it = {
        "Número do Item : NF Item (Todos)": ("1", "num"),
        "Código CFOP : NF Item (Todos)": (cfop or ND, "num"),
        "Descrição CFOP : NF Item (Todos)": (CFOP_TAB.get(cfop, ND), "tab"),
        "Valor Total : NF (Todos) SOMA": (total, "num"),
        "Valor da Nota Proporcional : NF Item (Todos) SOMA": (total, "num"),
        "ICMS: Base de Cálculo : NF Item (Todos) SOMA": (bc, "num"),
        "ICMS: Alíquota : NF Item (Todos) NOISE OR": (aliq, "num"),
        "ICMS: Valor do Tributo : NF Item (Todos) SOMA": (vicms, "num"),
        "ICMS por Substituição: Valor do Tributo : NF Item (Todos) SOMA": (vst, "num"),
        "Código NCM : NF Item (Todos)": ("00000000", "txt"),
        "CTe - Remetente das mercadorias transportadas: CNPJ/CPF de Conhecimento" + COMP: (rem_doc, "doc"),
        "CTe - Remetente das mercadorias transportadas: CNPJ/CPF de Conhecimento" + INFO: (rem_doc, "doc"),
        "CTe - Remetente das mercadorias transportadas: Nome de Conhecimento" + INFO:
            (first(text(rem, "xNome"), ND), "txt"),
        "CTe - Remetente das mercadorias transportadas: Município de Conhecimento" + INFO:
            (rem_mun, "mun"),
        "Descrição CTe - Indicador do 'papel' do tomador do serviço de Conhecimento" + COMP: (papel, "txt"),
        "Descrição CTe - Indicador do 'papel' do tomador do serviço de Conhecimento" + INFO: (papel, "txt"),
        "CTe - Outro tipo de Tomador: CNPJ/CPF de Conhecimento" + COMP: (outro or ND, "doc"),
        "CTe - Outro tipo de Tomador: CNPJ/CPF de Conhecimento" + INFO: (outro or ND, "doc"),
        "CTe - UF do início da prestação de Conhecimento" + COMP: (first(text(ide, "UFIni"), ND), "txt"),
        "CTe - Nome do Município do início da prestação de Conhecimento" + COMP:
            (first(text(ide, "xMunIni"), ND), "mun"),
        "CTe - UF do término da prestação de Conhecimento" + COMP: (first(text(ide, "UFFim"), ND), "txt"),
        "CTe - Nome do Município do término da prestação de Conhecimento" + COMP:
            (first(text(ide, "xMunFim"), ND), "mun"),
        "CTe - Informações do Destinatário do CT-e: CNPJ/CPF de Conhecimento" + COMP: (dest_doc, "doc"),
        "CTe - Informações do Destinatário do CT-e: Nome de Conhecimento" + COMP:
            (first(text(dest, "xNome"), ND), "txt"),
        "CTe - Local de Entrega constante na Nota Fiscal: Nome de Conhecimento" + COMP:
            (first(text(loc, "xNome"), ND), "txt"),
        "CTe - Observações Gerais de Conhecimento" + INFO: (first(text(compl, "xObs"), ND), "txt"),
    }
    return docf, {"1": it}, local(sub.tag) if sub is not None else "<ausente>"


def extract_nfe(root):
    nfe = root if local(root.tag) == "NFe" else child(root, "NFe")
    inf = child(nfe, "infNFe")
    ide = child(inf, "ide")
    dest = child(inf, "dest")
    vnf = num(child(child(inf, "total"), "ICMSTot"), "vNF") or num(child(inf, "total"), "vNFTot")
    prot = text(child(child(root, "protNFe"), "infProt"), "cStat")
    modelo = "Nota Fiscal de Consumidor Eletrônica" if text(ide, "mod") == "65" else "Nota Fiscal Eletrônica"
    docf = fmt_doc(inf, prot, "NFe", modelo)
    docf["CPF/CNPJ do Participante : NF (Todos)"] = (
        first(text(dest, "CNPJ"), text(dest, "CPF"), ND), "doc")
    docf["Nome do Participante : NF (Todos)"] = (first(text(dest, "xNome"), ND), "txt")
    docf["Número da Nota : NF Item (Todos)"] = (text(ide, "nNF") or ND, "num")
    docf["Entrada/Saída : NF (Todos)"] = ("Entrada" if text(ide, "tpNF") == "0" else "Saída", "txt")
    dets = children(inf, "det")
    multi = len(dets) > 1
    items, legais = {}, []
    for det in dets:
        n = det.attrib.get("nItem", "").strip()
        prod, imp = child(det, "prod"), child(det, "imposto")
        icms = child(imp, "ICMS")
        sub = next(iter(icms), None) if icms is not None else None
        ipi = child(child(imp, "IPI"), "IPITrib")
        pisst, cofst = child(imp, "PISST"), child(imp, "COFINSST")
        deson = num(sub, "vICMSDeson") if text(sub, "indDeduzDeson") == "1" else 0.0
        vpst = num(pisst, "vPIS") if text(pisst, "indSomaPISST") == "1" else 0.0
        vcst = num(cofst, "vCOFINS") if text(cofst, "indSomaCOFINSST") == "1" else 0.0
        vst = num(sub, "vICMSST") + num(sub, "vICMSMonoReten")
        vprod_ef = 0.0 if text(prod, "indTot") == "0" else num(prod, "vProd")
        fat_dir = text(child(prod, "veicProd"), "tpOp") == "2"
        st_parcela = 0.0 if fat_dir else (vst + num(sub, "vFCPST"))
        vb01 = round(vprod_ef - num(prod, "vDesc") - deson + st_parcela
                     + num(prod, "vFrete") + num(prod, "vSeg")
                     + num(prod, "vOutro") + num(child(imp, "II"), "vII")
                     + num(ipi, "vIPI")
                     + num(child(child(det, "impostoDevol"), "IPI"), "vIPIDevol")
                     + vpst + vcst, 2)
        vi = text(det, "vItem")
        legal = float(vi.replace(",", ".")) if vi else vb01
        legais.append(legal)
        cfop = text(prod, "CFOP")
        ncm = re.sub(r"\D", "", text(prod, "NCM")) or "00000000"
        pis = child(imp, "PIS"); cof = child(imp, "COFINS")
        pis_sub = any_child(pis, ("PISAliq", "PISQtde", "PISOutr"))
        cof_sub = any_child(cof, ("COFINSAliq", "COFINSQtde", "COFINSOutr"))
        items[n] = {
            "Número do Item : NF Item (Todos)": (n, "num"),
            "Código CFOP : NF Item (Todos)": (cfop or ND, "num"),
            "Descrição CFOP : NF Item (Todos)": (CFOP_TAB.get(cfop, ND), "tab"),
            "Código NCM : NF Item (Todos)": (ncm, "txt"),
            "Descrição NCM : NF Item (Todos)": (NCM_TAB.get(ncm, ND), "tab"),
            "Descrição da Mercadoria/Serviço : NF Item (Todos)": (first(text(prod, "xProd"), ND), "txt"),
            "Valor da Nota Proporcional : NF Item (Todos) SOMA": (legal, "num"),
            "Valor Total : NF (Todos) SOMA": (0.0 if multi else vnf, "num"),
            "Valor dos Descontos : NF Item (Todos) SOMA": (num(prod, "vDesc"), "num"),
            "Valor Seguro : NF (Todos) SOMA": (num(prod, "vSeg"), "num"),
            "COFINS: Alíquota ad valorem - Atributo : NF Item (Todos)":
                (num(cof_sub, "pCOFINS") or num(cof_sub, "vAliqProd"), "num"),
            "PIS: Alíquota ad valorem - Atributo : NF Item (Todos)":
                (num(pis_sub, "pPIS") or num(pis_sub, "vAliqProd"), "num"),
            "COFINS: Valor do Tributo : NF Item (Todos) SOMA":
                (num(cof_sub, "vCOFINS"), "num"),
            "PIS: Valor do Tributo : NF Item (Todos) SOMA": (num(pis_sub, "vPIS"), "num"),
            "IPI: Valor do Tributo : NF Item (Todos) SOMA": (num(ipi, "vIPI"), "num"),
            "ICMS: Alíquota : NF Item (Todos) NOISE OR": (num(sub, "pICMS") / 100.0, "num"),
            "ICMS: Base de Cálculo : NF Item (Todos) SOMA": (num(sub, "vBC"), "num"),
            "ICMS: Valor do Tributo : NF Item (Todos) SOMA":
                (num(sub, "vICMS") or num(sub, "vICMSMono"), "num"),
            "ICMS por Substituição: Valor do Tributo : NF Item (Todos) SOMA": (vst, "num"),
        }
    if multi:
        items["0"] = {
            "Número do Item : NF Item (Todos)": ("0", "num"),
            "Valor Total : NF (Todos) SOMA": (vnf, "num"),
            "Valor da Nota Proporcional : NF Item (Todos) SOMA": (0.0, "num"),
        }
    return docf, items, f"{len(dets)} item(ns), soma VB01-10={sum(legais):.2f}, vNF={vnf:.2f}"


def verdict(exp, got, kind):
    if kind == "info": return None
    if kind == "doc":
        f = lambda s: re.sub(r"[^0-9A-Za-z]", "", str(s)).upper()
        return f(exp) == f(got)
    if kind == "num":
        if str(exp).strip() == ND:
            return str(got).strip() == ND
        v = as_num(got)
        return v is not None and abs(float(exp) - v) <= 0.005
    if kind == "tab":
        f = lambda s: " ".join(str(s).split()).rstrip(".").casefold()
        return f(exp) == f(got)
    if kind == "mun":
        return str(exp).strip().casefold() == str(got).strip().casefold()
    return str(exp) == str(got)


def nfe_item_count(gen_doc):
    return sum(1 for i in gen_doc if i != "0")


def nfe_emit_cnpj(k, gen_doc):
    for row in gen_doc.values():
        doc = re.sub(r"[^0-9A-Za-z]", "", (row.get("CNPJ do Contribuinte : NF Item (Todos)") or "")).upper()
        if doc and doc != "ND":
            return doc
    return k[6:20]


def sample(common, gen, n, seed, min_itens, porcentagem=20.0):
    rng = random.Random(seed)
    nfes = [k for k in common if k[20:22] in ("55", "65")]
    if not nfes:
        print(f"  Universo: {len(common)} | CT-es")
        return sorted(rng.sample(common, min(n, len(common))))

    counts = {k: nfe_item_count(gen[k]) for k in nfes}
    multi = [k for k in nfes if counts[k] >= min_itens]
    pool = multi or nfes
    nota = (
        f"NFe >= {min_itens} itens: {len(multi)} elegíveis"
        if multi
        else f"AVISO: nenhuma NFe com >= {min_itens} itens; usando 1 item"
    )

    ordered = sorted(pool, key=lambda k: (-counts[k], k))
    qtd = min(n, len(ordered))
    top_target = min(round(qtd * porcentagem / 100.0), len(ordered))

    top_selected = []
    seen_emits = set()
    for k in ordered:
        if len(top_selected) >= top_target:
            break
        emit = nfe_emit_cnpj(k, gen[k])
        if emit not in seen_emits:
            seen_emits.add(emit)
            top_selected.append(k)

    if len(top_selected) < top_target:
        chosen = set(top_selected)
        for k in ordered:
            if len(top_selected) >= top_target:
                break
            if k not in chosen:
                chosen.add(k)
                top_selected.append(k)

    top_set = set(top_selected)
    rest = [k for k in ordered if k not in top_set]
    rand_target = min(qtd - len(top_selected), len(rest))
    rand_selected = rng.sample(rest, rand_target)

    selected = sorted(top_selected + rand_selected, key=lambda k: (-counts[k], k))
    max_it = counts[ordered[0]] if ordered else 0
    print(
        f"  Universo: {len(common)} | {nota} | max_itens={max_it} "
        f"| porcentagem={porcentagem:g}% -> top={len(top_selected)} "
        f"({len(seen_emits)} emitentes distintos), random={len(rand_selected)}"
    )
    return selected


def main():
    examples = (
        "Exemplos:\n"
        "  # Auditar 30 NF-es (20% com maior nº de itens de emitentes distintos + 80% aleatórias)\n"
        "  verificar-chave.py -r DadosAdicionais-NFe.csv -g documentos_fiscais-nfes.csv -n 30 -d\n\n"
        "  # Auditar 20 NF-es com 50% no topo (maior nº de itens) e seed personalizada\n"
        "  verificar-chave.py -r DadosAdicionais-NFe.csv -g documentos_fiscais-nfes.csv -n 20 -p 50 -s 42 -d\n\n"
        "  # Auditar 30 NF-es 100% aleatórias (-p 0) ou 100% maiores em nº de itens (-p 100)\n"
        "  verificar-chave.py -r DadosAdicionais-NFe.csv -g documentos_fiscais-nfes.csv -n 30 -p 0\n"
        "  verificar-chave.py -r DadosAdicionais-NFe.csv -g documentos_fiscais-nfes.csv -n 30 -p 100\n\n"
        "  # Auditar 30 CT-es\n"
        "  verificar-chave.py -r DadosAdicionais-CTe.csv -g documentos_fiscais-ctes.csv -n 30 -s 1973 -d\n\n"
        "  # Auditar chaves específicas (também aceita flags longas --receita, --gerado, etc.)\n"
        "  verificar-chave.py CHAVE1 CHAVE2 -r DadosAdicionais-NFe.csv -g documentos_fiscais-nfes.csv"
    )
    ap = argparse.ArgumentParser(
        description="Auditoria tripla: XML original (fonte da verdade) vs ContÁgil vs read-xml.",
        epilog=examples,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    ap.add_argument("keys", nargs="*", help="Chaves de acesso de 44 caracteres para auditoria pontual")
    ap.add_argument("-n", "--qtd", type=int, help="Quantidade de documentos a auditar (quando não informar chaves)")
    ap.add_argument("-s", "--seed", type=int, default=1973, help="Semente aleatória para a fração randômica (padrão: 1973)")
    ap.add_argument("-m", "--min-itens", type=int, default=2, help="Mínimo de itens para NF-e elegível (padrão: 2; fallback 1)")
    ap.add_argument(
        "-p",
        "--porcentagem",
        type=float,
        default=20.0,
        help="Porcentagem (0 a 100) das vagas reservada às NF-es com mais itens, priorizando emitentes distintos (padrão: 20)",
    )
    ap.add_argument("-r", "--receita", required=True, help="CSV de referência da Receita / ContÁgil")
    ap.add_argument("-g", "--gerado", required=True, help="CSV gerado pelo read-xml -r")
    ap.add_argument("-z", "--zip-dir", default=".", help="Diretório raiz com os arquivos .zip/.xml (padrão: .)")
    ap.add_argument("-d", "--so-divergentes", action="store_true", help="Exibe apenas colunas que divergem do XML")
    a = ap.parse_args()
    if not a.keys and not a.qtd:
        ap.error("informe chaves ou -n N")
    if a.qtd is not None and a.qtd <= 0:
        ap.error("-n/--qtd deve ser maior que zero")
    if not (0.0 <= a.porcentagem <= 100.0):
        ap.error("--porcentagem deve estar entre 0 e 100")

    ref, gen = load_csv(a.receita), load_csv(a.gerado)
    common = sorted(set(ref) & set(gen))
    print("=== Índice (diretório central, sem descompressão) ===")
    idx = build_index(a.zip_dir)
    print(f"  {len(idx)} chaves indexadas | CONFAZ={len(CFOP_TAB)} NCM={len(NCM_TAB)}")
    keys = (
        [k.upper() for k in a.keys]
        if a.keys
        else sample(common, gen, a.qtd, a.seed, a.min_itens, a.porcentagem)
    )
    if not a.keys: print(f"  Seed={a.seed} | sorteadas: {len(keys)}")

    rx_diff, ct_cols, checked = 0, defaultdict(int), 0
    for k in keys:
        ent = idx.get(k)
        print("=" * 100); print(f"CHAVE: {k}")
        if ent is None:
            print("  XML não localizado pelo índice."); continue
        try: root = ET.fromstring(decode(read_entry(ent)))
        except ET.ParseError as e:
            print(f"  XML ilegível: {e}"); continue
        if own_key(root) != k:
            print("  IGNORADO: chave própria divergente (evento?)."); continue
        is_nfe = k[20:22] in ("55", "65")
        docf, items, nota = extract_nfe(root) if is_nfe else extract_cte(root)
        print(f"XML  : {ent[0]}")
        print(f"[{'NFe' if is_nfe else 'CTe'}] {nota}")
        rows = []
        for it, fields in sorted(items.items(), key=lambda kv: int(kv[0]) if kv[0].isdigit() else 0):
            merged = dict(docf); merged.update(fields)
            for col, (exp, kind) in merged.items():
                rv = ref.get(k, {}).get(it, {}).get(col, "?")
                gv = gen.get(k, {}).get(it, {}).get(col, "?")
                if rv == "?" and gv == "?": continue
                ok, okc = verdict(exp, gv, kind), verdict(exp, rv, kind)
                if ok is not None:
                    checked += 1
                    if not ok: rx_diff += 1
                    if not okc: ct_cols[col] += 1
                rows.append((it, col, exp, rv, gv, ok, okc))
        print(f"  {'It':>3} {'Campo':<44} {'XML/regra':>18} {'ContÁgil':>16} {'read-xml':>16}  rx   ct")
        for it, col, exp, rv, gv, ok, okc in rows:
            if a.so_divergentes and ok is not False and okc is not False: continue
            m = lambda b: "--" if b is None else ("OK" if b else "DIFF")
            sx = f"{exp:.4f}" if isinstance(exp, float) else str(exp)
            print(f"  {it:>3} {col[:44]:<44} {sx[:18]:>18} {str(rv)[:16]:>16} {str(gv)[:16]:>16}"
                  f"  {m(ok):<4} {m(okc)}")
            if ok is False or okc is False:
                print(f"        XML: {exp}")
                print(f"        CT : {rv}")
                print(f"        RX : {gv}")
    print("=" * 100)
    print(f"RESULTADO: {len(keys)} doc(s) | {checked} comparações | read-xml vs XML: {rx_diff} divergência(s)")
    if ct_cols:
        print(f"\nContÁgil vs XML — {len(ct_cols)} coluna(s):")
        for col, n in sorted(ct_cols.items(), key=lambda kv: -kv[1]):
            print(f"  {n:>5}  {col}")
    return 1 if rx_diff else 0


if __name__ == "__main__":
    raise SystemExit(main())
