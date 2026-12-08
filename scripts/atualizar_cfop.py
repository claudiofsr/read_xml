#!/usr/bin/env python3
"""
atualizar_cfop.py — Atualiza `src/export/cfop.rs` a partir da fonte da verdade de CFOP.

FONTE DA VERDADE (única):
  Planilha do Portal Nacional da NF-e, IT 2023.002 (XLSX):
    https://www.nfe.fazenda.gov.br/portal/principal.aspx
    → Documentos → Diversos → Informe Técnico 2023.002 → Tabela de CFOP
  Adotam-se CÓDIGO e TÍTULO conforme a planilha — sempre.
  Na planilha, usa-se a coluna TÍTULO. A coluna DESCRIÇÃO é a nota
  explicativa longa (muitas vezes 'Classificam-se neste código...')
  e NÃO é usada como descrição do código.

Não há outra fonte. Qualquer descrição que não venha da planilha
é dado errado. O CSV só é aceito como exportação manual da própria
planilha (mesmos códigos, mesma coluna TÍTULO).

Sem dependências externas (usa apenas biblioteca padrão do Python).
"""

import argparse
import csv
from datetime import datetime
from pathlib import Path
import re
import sys
import xml.etree.ElementTree as ET
import zipfile


# Fonte da verdade (XLSX, IT 2023.002). Página estável do Portal da NF-e.
NF_E_PORTAL_URL = "https://www.nfe.fazenda.gov.br/portal/principal.aspx"
NF_E_XLSX_COMO_BAIXAR = (
    f"Baixe a planilha IT 2023.002 em {NF_E_PORTAL_URL} "
    "(Documentos → Diversos → Informe Técnico 2023.002 → Tabela de CFOP) "
    "e salve em scripts/ como Tabela_CFOP.xlsx."
)


def clean_desc(raw: str) -> str:
    text = " ".join(raw.split()).strip()
    return text.rstrip(".") if text.endswith("..") else text


def parse_xlsx_stdlib(xlsx_path: Path) -> dict[int, str]:
    """Lê a planilha (IT 2023.002, Portal NF-e) — FONTE DA VERDADE.

    Usa apenas zipfile + ElementTree. Adota a coluna TÍTULO;
    a coluna DESCRIÇÃO é nota explicativa, não descrição.
    """
    ns = {"s": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
    with zipfile.ZipFile(xlsx_path) as zf:
        shared: list[str] = []
        if "xl/sharedStrings.xml" in zf.namelist():
            root_ss = ET.fromstring(zf.read("xl/sharedStrings.xml"))
            for si in root_ss.findall("s:si", ns):
                shared.append("".join(t.text or "" for t in si.iterfind(".//s:t", ns)))

        sheet_name = next(
            n for n in sorted(zf.namelist()) if n.startswith("xl/worksheets/sheet") and n.endswith(".xml")
        )
        root_ws = ET.fromstring(zf.read(sheet_name))

        def cell_val(c: ET.Element) -> str:
            t = c.attrib.get("t", "")
            v = c.find("s:v", ns)
            if v is None or v.text is None:
                is_el = c.find("s:is", ns)
                return "".join(x.text or "" for x in is_el.iterfind(".//s:t", ns)) if is_el is not None else ""
            if t == "s":
                return shared[int(v.text)]
            return v.text

        def col_index_from_ref(ref: str) -> int | None:
            letters = "".join(ch for ch in ref if ch.isalpha()).upper()
            if not letters:
                return None
            idx = 0
            for ch in letters:
                idx = idx * 26 + (ord(ch) - ord("A") + 1)
            return idx - 1

        table_rows: list[list[str]] = []
        for row in root_ws.findall(".//s:sheetData/s:row", ns):
            row_vals: list[str] = []
            for pos, c in enumerate(row.findall("s:c", ns)):
                col_idx = col_index_from_ref(c.attrib.get("r", ""))
                if col_idx is None:
                    col_idx = pos
                while len(row_vals) <= col_idx:
                    row_vals.append("")
                row_vals[col_idx] = cell_val(c).strip()
            if any(row_vals):
                table_rows.append(row_vals)

    if not table_rows:
        raise RuntimeError(f"Nenhuma linha encontrada em {xlsx_path}.")

    # Localiza linha de cabeçalho contendo CFOP, TÍTULO e DESCRIÇÃO.
    # A planilha tem as duas colunas, com papéis diferentes — NÃO são
    # intercambiáveis:
    #   TÍTULO    = texto curto, o que o `cfop.rs` sempre usou
    #               (ex.: 1101 = "Compra para industrialização...").
    #   DESCRIÇÃO = nota explicativa longa, muitas vezes começando com
    #               "Classificam-se neste código..." (ex.: 1101).
    # Adota-se o TÍTULO. A DESCRIÇÃO só entra se o título vier vazio
    # naquela linha — e nunca se ela for nota explicativa.
    header_idx = 0
    cfop_col = 0
    titulo_col: int | None = None
    descri_col: int | None = None
    found_header = False
    for idx, r in enumerate(table_rows[:15]):
        upper = [c.upper() for c in r]
        for ci, col in enumerate(upper):
            if "CFOP" in col and "GRUPO" not in col:
                header_idx = idx
                cfop_col = ci
                for di, dcol in enumerate(upper):
                    if di == ci:
                        continue
                    if "TÍTULO" in dcol or "TITULO" in dcol:
                        titulo_col = di
                    elif "DESCRI" in dcol:
                        descri_col = di
                found_header = True
                break
        if found_header:
            break
    if titulo_col is None and descri_col is None:
        titulo_col = 1

    rows: dict[int, str] = {}
    for r in table_rows[header_idx + 1 :]:
        if cfop_col >= len(r):
            continue
        digits = re.sub(r"\D", "", r[cfop_col])
        titulo = clean_desc(r[titulo_col]) if titulo_col is not None and titulo_col < len(r) else ""
        descri = clean_desc(r[descri_col]) if descri_col is not None and descri_col < len(r) else ""
        # Título prevalece. Descrição só como último recurso, e só se
        # não for nota explicativa ("Classificam-se...").
        desc = titulo
        if not desc and descri and not descri.lower().startswith("classificam"):
            desc = descri
        if len(digits) == 4 and desc:
            rows[int(digits)] = desc
    return rows


def parse_csv_file(csv_path: Path) -> dict[int, str]:
    """CSV local — aceito SOMENTE como exportação manual da planilha.

    Tem que ser a mesma tabela: mesmos códigos, mesma coluna TÍTULO
    da planilha IT 2023.002. Qualquer CSV de outra origem é dado errado.
    """
    raw = csv_path.read_text(encoding="utf-8-sig")
    delim = ";" if raw.count(";") >= raw.count(",") else ","
    rows: dict[int, str] = {}
    for r in csv.reader(raw.splitlines(), delimiter=delim):
        if len(r) < 2:
            continue
        digits = re.sub(r"\D", "", r[0])
        desc = clean_desc(r[1])
        if len(digits) == 4 and desc:
            rows[int(digits)] = desc
    return rows


def _rust_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def render_rust(rows: dict[int, str], source_note: str) -> str:
    sorted_items = sorted(rows.items(), key=lambda x: x[0])
    # Descrições-canônicas: as que estão NA TABELA GERADA (fonte da verdade).
    exp_5352 = rows.get(5352, "")
    exp_7949 = rows.get(7949, "")
    # Âncora INDEPENDENTE da tabela gerada (senão o teste seria tautologia):
    # prova que a descrição veio completa. Na planilha IT 2023.002 v2.10,
    # 5929/6929 terminam em "...acobertada por documento fiscal do varejo."
    anchor = "documento fiscal do varejo"
    lines = [
        "//! # Tabela Oficial de CFOP (Código Fiscal de Operações e Prestações)",
        "//!",
        f"//! Gerado automaticamente por `./scripts/atualizar_cfop.py` ({source_note}).",
        "//! Fonte da verdade: Portal Nacional da NF-e, IT 2023.002 (XLSX), coluna TÍTULO.",
        "",
        'const ND: &str = "<N/D>";',
        "",
        "/// Tabela oficial de CFOP, ordenada por código para busca binária.",
        "static CFOP_TABLE: &[(u16, &str)] = &[",
    ]
    for code, desc in sorted_items:
        lines.append(f"    ({code}, {_rust_str(desc)}),")
    lines += [
        "];",
        "",
        "/// Busca binária O(log N) na tabela oficial de descrições de CFOP.",
        "pub fn lookup_cfop_desc(cfop: &str) -> &'static str {",
        "    let Ok(code) = cfop.trim().parse::<u16>() else {",
        "        return ND;",
        "    };",
        "",
        "    match CFOP_TABLE.binary_search_by_key(&code, |&(k, _)| k) {",
        "        Ok(idx) => CFOP_TABLE[idx].1,",
        "        Err(_) => ND,",
        "    }",
        "}",
        "",
        "#[cfg(test)]",
        "mod tests {",
        "    use super::*;",
        "",
        "    #[test]",
        "    fn test_lookup_cfop_desc() {",
        "        assert_eq!(",
        '            lookup_cfop_desc("5352"),',
        f"            {_rust_str(exp_5352)}",
        "        );",
        "        assert_eq!(",
        '            lookup_cfop_desc("7949"),',
        f"            {_rust_str(exp_7949)}",
        "        );",
        '        assert_eq!(lookup_cfop_desc("9999"), "<N/D>");',
        "    }",
        "",
        "    /// Regressão: nota explicativa ('Classificam-se neste código...') não é descrição.",
        "    /// Nenhuma descrição pode conter nota explicativa embutida.",
        "    #[test]",
        "    fn test_cfop_sem_nota_classificam_se() {",
        "        assert_eq!(",
        '            lookup_cfop_desc("7949"),',
        f"            {_rust_str(exp_7949)}",
        "        );",
        "        for (code, desc) in CFOP_TABLE {",
        "            assert!(",
        '                !desc.to_lowercase().contains("classificam-se"),',
        '                "CFOP {code} com nota explicativa embutida: {desc}"',
        "            );",
        "        }",
        "    }",
        "",
        "    /// Regressão: descrições não podem sair truncadas.",
        "    /// 5929/6929 têm que vir completas, até '...documento fiscal do varejo.'.",
        "    #[test]",
        "    fn test_cfop_descricoes_nao_truncadas() {",
        "        for code in [5929u16, 6929u16] {",
        "            let desc = lookup_cfop_desc(&code.to_string());",
        "            assert!(",
        f'                desc.contains({_rust_str(anchor)}),',
        '                "CFOP {code} truncado: {desc}"',
        "            );",
        "        }",
        "    }",
        "}",
        "",
    ]
    text = "\n".join(lines)
    if "#[test]" in text.partition("#[cfg(test)]")[0]:
        raise RuntimeError("Template corrompido: #[test] fora do módulo de testes.")
    return text


def _find_default_xlsx() -> Path | None:
    scripts_dir = Path(__file__).resolve().parent
    candidates = [q for q in scripts_dir.glob("*.xlsx") if "cfop" in q.name.lower() or "2023" in q.name or "tabela" in q.name.lower()]
    if not candidates:
        candidates = list(scripts_dir.glob("*.xlsx"))
    return max(candidates, key=lambda q: q.stat().st_mtime) if candidates else None


def main() -> int:
    parser = argparse.ArgumentParser(description="Atualiza src/export/cfop.rs a partir da fonte da verdade (planilha NF-e IT 2023.002).")
    parser.add_argument("--xlsx", type=Path, help="Planilha XLSX oficial (Portal NF-e IT 2023.002) — fonte da verdade")
    parser.add_argument("--csv", type=Path, help="CSV exportado MANUALMENTE da planilha IT 2023.002 (codigo;descricao)")
    args = parser.parse_args()

    # Única fonte: a planilha. Sem ela, o script ERRA — não inventa dados.
    if args.xlsx:
        rows = parse_xlsx_stdlib(args.xlsx)
        note = f"XLSX {args.xlsx.name} em {datetime.now().strftime('%Y-%m-%d')}"
    elif args.csv:
        rows = parse_csv_file(args.csv)
        note = f"CSV (exportado da planilha) {args.csv.name} em {datetime.now().strftime('%Y-%m-%d')}"
    else:
        default_xlsx = _find_default_xlsx()
        if default_xlsx is not None:
            print(f"Usando fonte da verdade: {default_xlsx.name} (Portal NF-e, IT 2023.002)")
            rows = parse_xlsx_stdlib(default_xlsx)
            note = f"XLSX {default_xlsx.name} em {datetime.now().strftime('%Y-%m-%d')}"
        else:
            print("Erro: nenhum XLSX da NF-e em scripts/ — e a planilha é a única fonte.", file=sys.stderr)
            print(f"  {NF_E_XLSX_COMO_BAIXAR}", file=sys.stderr)
            return 1

    if len(rows) < 100:
        print(
            f"Erro: apenas {len(rows)} códigos CFOP extraídos; verifique o formato da fonte.",
            file=sys.stderr,
        )
        return 1

    out_path = Path(__file__).resolve().parent.parent / "src/export/cfop.rs"
    if not out_path.parent.exists():
        print("Erro: execute a partir da raiz do projeto read_xml.", file=sys.stderr)
        return 1

    out_path.write_text(render_rust(rows, note), encoding="utf-8")
    print(f"Atualizado {out_path} com {len(rows)} códigos CFOP ({note}).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())