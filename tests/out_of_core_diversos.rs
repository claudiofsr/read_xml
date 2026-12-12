//! Regressão: paridade entre modo em memória (`-r --diversos`) e out-of-core (`-rb --diversos`)
//! quando uma NF-e referencia um CT-e via `<NFref><refCTe>` e conformidade de formatação das chaves.

use std::fs;
use std::process::Command;

#[test]
fn test_paridade_memoria_vs_out_of_core_com_diversos() {
    let dir_xml = tempfile::tempdir().expect("dir xml");
    let dir_mem = tempfile::tempdir().expect("dir memoria");
    let dir_ooc = tempfile::tempdir().expect("dir out-of-core");

    let k_cte = "35260111111111000191570010000000011000000011";
    let k_nfe = "35260122222222000191550010000000101000000101";

    let cte_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
  <CTe>
    <infCte Id="CTe{k_cte}" versao="4.00">
      <ide><CFOP>5352</CFOP><nCT>1</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi><UFIni>SP</UFIni><xMunIni>SAO PAULO</xMunIni><UFFim>SP</UFFim><xMunFim>CAMPINAS</xMunFim><toma3><toma>3</toma></toma3></ide>
      <emit><CNPJ>11111111000191</CNPJ><xNome>TRANSPORTADORA MODELO LTDA</xNome><CRT>3</CRT></emit>
      <rem><CNPJ>22222222000191</CNPJ><xNome>REMETENTE MODELO LTDA</xNome></rem>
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
      <ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF><NFref><refCTe>{k_cte}</refCTe></NFref></ide>
      <emit><CNPJ>22222222000191</CNPJ><xNome>REMETENTE MODELO LTDA</xNome><CRT>3</CRT></emit>
      <dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <det nItem="1"><prod><xProd>MERCADORIA EXEMPLO</xProd><NCM>84713019</NCM><CFOP>5102</CFOP><vProd>1000.00</vProd></prod><imposto><ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>1000.00</vBC><pICMS>18.00</pICMS><vICMS>180.00</vICMS></ICMS00></ICMS></imposto></det>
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
    let out_mem = Command::new(bin)
        .args(["-catr", "--diversos", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_mem.path())
        .output()
        .expect("executar modo em memória");
    assert!(
        out_mem.status.success(),
        "memória falhou: {}",
        String::from_utf8_lossy(&out_mem.stderr)
    );

    let out_ooc = Command::new(bin)
        .args(["-catrb", "--diversos", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_ooc.path())
        .output()
        .expect("executar modo out-of-core");
    assert!(
        out_ooc.status.success(),
        "out-of-core falhou: {}",
        String::from_utf8_lossy(&out_ooc.stderr)
    );

    for csv_name in ["documentos_fiscais-ctes.csv", "documentos_fiscais-nfes.csv"] {
        let a = fs::read_to_string(dir_mem.path().join(csv_name)).unwrap();
        let b = fs::read_to_string(dir_ooc.path().join(csv_name)).unwrap();
        assert_eq!(
            a, b,
            "Divergência entre memória e out-of-core em {csv_name}"
        );
    }

    let ctes_csv = fs::read_to_string(dir_ooc.path().join("documentos_fiscais-ctes.csv")).unwrap();
    let nfes_csv = fs::read_to_string(dir_ooc.path().join("documentos_fiscais-nfes.csv")).unwrap();

    assert!(
        ctes_csv.contains(k_nfe),
        "CT-e no modo -rb --diversos deveria herdar a chave da NF-e vinculada: {ctes_csv}"
    );
    for (csv, key) in [(&ctes_csv, k_cte), (&ctes_csv, k_nfe), (&nfes_csv, k_nfe)] {
        assert!(
            !csv.contains(&format!("'{key}'")),
            "Chave com apóstrofo: {key}"
        );
        assert!(
            !csv.contains(&format!("\"{key}\"")),
            "Chave com aspas: {key}"
        );
    }
}
