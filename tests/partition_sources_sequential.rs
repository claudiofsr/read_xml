//! Regressão: pré-varredura de fontes permanece sequencial e determinística.
//!
//! Motivo: `ZipArchive::new` carrega o Central Directory inteiro; paralelizar
//! `partition_sources_with_xml` elevaria o pico de RAM proporcionalmente ao
//! número de `.zip`s abertos em paralelo. O paralelismo correto é intra-ZIP
//! (`for_each_xml`).

use std::fs;
use std::process::Command;
use tempfile::tempdir;

/// Garante que a função de partição continua presente e que a pré-varredura
/// não usa `par_iter` / `into_par_iter` no arquivo-fonte (contrato de memória).
#[test]
fn test_partition_sources_contrato_sequencial_no_fonte() {
    let src = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/pipeline/zip_source.rs"
    ));
    assert!(
        src.contains("pub fn partition_sources_with_xml"),
        "partition_sources_with_xml deve existir"
    );
    // A função deve iterar com .iter() (sequencial), não com par_iter.
    let fn_start = src
        .find("pub fn partition_sources_with_xml")
        .expect("assinatura");
    let after = &src[fn_start..];
    let fn_end = after
        .find("\n}\n")
        .map_or_else(|| after.len().min(1200), |i| i + 3);
    let corpo = &after[..fn_end];
    assert!(
        corpo.contains("zip_paths.iter()") || corpo.contains("for path in zip_paths"),
        "pré-varredura deve ser sequencial (iter / for path in zip_paths)"
    );
    assert!(
        !corpo.contains("par_iter") && !corpo.contains("into_par_iter"),
        "partition_sources_with_xml NÃO pode usar Rayon (pico de RAM do Central Directory)"
    );
}

/// Paridade mínima memória vs out-of-core sobre um único XML solto:
/// ambos os modos devem produzir o mesmo CSV de NF-e (sem `-b` e com `-b`).
#[test]
fn test_paridade_memoria_vs_buffer_xml_solto() {
    let dir_xml = tempdir().expect("dir xml");
    let dir_mem = tempdir().expect("dir mem");
    let dir_buf = tempdir().expect("dir buf");

    let k_nfe = "35260111111111000191550010000000101000000101";
    let nfe_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
  <NFe>
    <infNFe Id="NFe{k_nfe}" versao="4.00">
      <ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
      <emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA MODELO LTDA</xNome><CRT>3</CRT></emit>
      <dest><CNPJ>22222222000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <det nItem="1"><prod><xProd>ITEM TESTE</xProd><NCM>84713019</NCM><CFOP>5102</CFOP><vProd>100.00</vProd></prod>
        <imposto><ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>100.00</vBC><pICMS>18.00</pICMS><vICMS>18.00</vICMS></ICMS00></ICMS></imposto>
      </det>
      <total><ICMSTot><vProd>100.00</vProd><vNF>100.00</vNF></ICMSTot></total>
      <transp><modFrete>0</modFrete></transp>
    </infNFe>
  </NFe>
  <protNFe versao="4.00"><infProt><chNFe>{k_nfe}</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#
    );
    fs::write(dir_xml.path().join("nfe.xml"), nfe_xml).unwrap();

    let bin = env!("CARGO_BIN_EXE_read-xml");

    let out_mem = Command::new(bin)
        .args(["-catr", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_mem.path())
        .output()
        .expect("executar modo memória");
    assert!(
        out_mem.status.success(),
        "memória falhou: {}",
        String::from_utf8_lossy(&out_mem.stderr)
    );

    let out_buf = Command::new(bin)
        .args(["-catrb", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_buf.path())
        .output()
        .expect("executar modo buffer");
    assert!(
        out_buf.status.success(),
        "buffer falhou: {}",
        String::from_utf8_lossy(&out_buf.stderr)
    );

    let csv_name = "documentos_fiscais-nfes.csv";
    let a = fs::read_to_string(dir_mem.path().join(csv_name)).expect("csv mem");
    let b = fs::read_to_string(dir_buf.path().join(csv_name)).expect("csv buf");
    assert_eq!(a, b, "divergência memória vs -b em {csv_name}");
    assert!(a.contains(k_nfe), "chave da NF-e deve aparecer no CSV");
    assert!(
        !a.contains(&format!("'{k_nfe}'")) && !a.contains(&format!("\"{k_nfe}\"")),
        "chave não deve ter aspas nem apóstrofos"
    );
}

/// Paridade memória vs `-b` com CT-e ↔ NF-e correlacionados (layout 56 colunas).
/// Cobre o caminho padrão (todas as chaves) e o modo `--diversos` (*DIVERSOS* / <N/D>).
#[test]
fn test_paridade_memoria_vs_buffer_cte_nfe_correlacionados() {
    let dir_xml = tempdir().expect("dir xml");
    let k_cte = "35260111111111000191570010000000011000000011";
    let k_nfe = "35260122222222000191550010000000101000000101";

    let cte_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
  <CTe>
    <infCte Id="CTe{k_cte}" versao="4.00">
      <ide><CFOP>5352</CFOP><nCT>1</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi>
        <UFIni>SP</UFIni><xMunIni>SAO PAULO</xMunIni><UFFim>SP</UFFim><xMunFim>CAMPINAS</xMunFim>
        <toma3><toma>3</toma></toma3>
      </ide>
      <emit><CNPJ>11111111000191</CNPJ><xNome>TRANSPORTADORA MODELO LTDA</xNome><CRT>3</CRT></emit>
      <rem><CNPJ>22222222000191</CNPJ><xNome>REMETENTE MODELO LTDA</xNome>
        <infNFe><chave>{k_nfe}</chave></infNFe>
      </rem>
      <dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <vPrest><vTPrest>250.00</vTPrest><vRec>250.00</vRec></vPrest>
      <imp><ICMS><ICMS00><CST>00</CST><vBC>250.00</vBC><pICMS>12.00</pICMS><vICMS>30.00</vICMS></ICMS00></ICMS></imp>
    </infCte>
  </CTe>
  <protCTe versao="4.00"><infProt><chCTe>{k_cte}</chCTe><cStat>100</cStat></infProt></protCTe>
</cteProc>"#
    );
    let nfe_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
  <NFe>
    <infNFe Id="NFe{k_nfe}" versao="4.00">
      <ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF>
        <NFref><refCTe>{k_cte}</refCTe></NFref>
      </ide>
      <emit><CNPJ>22222222000191</CNPJ><xNome>REMETENTE MODELO LTDA</xNome><CRT>3</CRT></emit>
      <dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <det nItem="1">
        <prod><xProd>MERCADORIA EXEMPLO</xProd><NCM>84713019</NCM><CFOP>5102</CFOP><vProd>1000.00</vProd></prod>
        <imposto><ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>1000.00</vBC><pICMS>18.00</pICMS><vICMS>180.00</vICMS></ICMS00></ICMS></imposto>
      </det>
      <total><ICMSTot><vProd>1000.00</vProd><vNF>1000.00</vNF></ICMSTot></total>
      <transp><modFrete>0</modFrete></transp>
    </infNFe>
  </NFe>
  <protNFe versao="4.00"><infProt><chNFe>{k_nfe}</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#
    );
    fs::write(dir_xml.path().join("cte.xml"), cte_xml).unwrap();
    fs::write(dir_xml.path().join("nfe.xml"), nfe_xml).unwrap();

    let bin = env!("CARGO_BIN_EXE_read-xml");
    let csvs = ["documentos_fiscais-ctes.csv", "documentos_fiscais-nfes.csv"];

    for diversos in [false, true] {
        let dir_mem = tempdir().expect("dir mem");
        let dir_buf = tempdir().expect("dir buf");
        let mut args_mem = vec!["-catr"];
        let mut args_buf = vec!["-catrb"];
        if diversos {
            args_mem.push("--diversos");
            args_buf.push("--diversos");
        }
        args_mem.extend(["-p"]);
        args_buf.extend(["-p"]);

        let out_mem = Command::new(bin)
            .args(&args_mem)
            .arg(dir_xml.path())
            .current_dir(dir_mem.path())
            .output()
            .expect("memória");
        assert!(
            out_mem.status.success(),
            "memória (diversos={diversos}) falhou: {}",
            String::from_utf8_lossy(&out_mem.stderr)
        );

        let out_buf = Command::new(bin)
            .args(&args_buf)
            .arg(dir_xml.path())
            .current_dir(dir_buf.path())
            .output()
            .expect("buffer");
        assert!(
            out_buf.status.success(),
            "buffer (diversos={diversos}) falhou: {}",
            String::from_utf8_lossy(&out_buf.stderr)
        );

        for name in csvs {
            let a = fs::read_to_string(dir_mem.path().join(name)).unwrap_or_default();
            let b = fs::read_to_string(dir_buf.path().join(name)).unwrap_or_default();
            assert_eq!(
                a, b,
                "divergência memória vs -b em {name} (diversos={diversos})"
            );
        }

        let ctes = fs::read_to_string(dir_buf.path().join(csvs[0])).unwrap_or_default();
        let nfes = fs::read_to_string(dir_buf.path().join(csvs[1])).unwrap_or_default();
        assert!(ctes.contains(k_cte), "CT-e ausente no CSV");
        assert!(nfes.contains(k_nfe), "NF-e ausente no CSV");
        for key in [k_cte, k_nfe] {
            assert!(
                !ctes.contains(&format!("'{key}'")) && !nfes.contains(&format!("'{key}'")),
                "chave com apóstrofo: {key}"
            );
            assert!(
                !ctes.contains(&format!("\"{key}\"")) && !nfes.contains(&format!("\"{key}\"")),
                "chave com aspas: {key}"
            );
        }
    }
}
