//! Regressão: limpeza de escapes literais (`\n`, `\r`, `\t`) ativa por padrão,
//! preservada com `--keep-escapes` e colapso de espaços via `--collapse-spaces`.

use std::fs;
use std::process::Command;

#[test]
fn test_limpa_escapes_por_padrao_keep_escapes_e_collapse_spaces() {
    let dir_xml = tempfile::tempdir().expect("dir xml");
    let dir_padrao = tempfile::tempdir().expect("dir padrao");
    let dir_collapse = tempfile::tempdir().expect("dir collapse");
    let dir_keep = tempfile::tempdir().expect("dir keep");

    let k_nfe = "35260111111111000191550010000000101000000101";
    let nfe_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
  <NFe>
    <infNFe Id="NFe{k_nfe}" versao="4.00">
      <ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
      <emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA MODELO LTDA</xNome><CRT>3</CRT></emit>
      <dest><CNPJ>22222222000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <det nItem="1"><prod><xProd>ITEM TESTE</xProd><NCM>84713019</NCM><CFOP>5102</CFOP><vProd>100.00</vProd></prod><imposto><ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>100.00</vBC><pICMS>18.00</pICMS><vICMS>18.00</vICMS></ICMS00></ICMS></imposto></det>
      <total><ICMSTot><vProd>100.00</vProd><vNF>100.00</vNF></ICMSTot></total>
      <transp><modFrete>0</modFrete></transp>
      <infAdic><infCpl>Base:  100\nPedido: 123\tObs\r\nFim\n</infCpl></infAdic>
    </infNFe>
  </NFe>
  <protNFe versao="4.00"><infProt><chNFe>{k_nfe}</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#
    );
    fs::write(dir_xml.path().join("nfe.xml"), nfe_xml).unwrap();

    let bin = env!("CARGO_BIN_EXE_read-xml");

    // 1. Padrão: limpa escapes literais (\n, \t, \r\n), mas mantém espaços duplos originais.
    let out_def = Command::new(bin)
        .args(["-catr", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_padrao.path())
        .output()
        .expect("executar padrão");
    assert!(
        out_def.status.success(),
        "falhou: {}",
        String::from_utf8_lossy(&out_def.stderr)
    );
    let csv_def =
        fs::read_to_string(dir_padrao.path().join("documentos_fiscais-nfes.csv")).unwrap();
    assert!(csv_def.contains("Informações do contribuinte: Base:  100 Pedido: 123 Obs Fim"));
    assert!(!csv_def.contains(r"\n"));

    // 2. Com --collapse-spaces: limpa escapes literais e colapsa espaços múltiplos.
    let out_col = Command::new(bin)
        .args(["-catr", "--collapse-spaces", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_collapse.path())
        .output()
        .expect("executar --collapse-spaces");
    assert!(
        out_col.status.success(),
        "falhou: {}",
        String::from_utf8_lossy(&out_col.stderr)
    );
    let csv_col =
        fs::read_to_string(dir_collapse.path().join("documentos_fiscais-nfes.csv")).unwrap();
    assert!(csv_col.contains("Informações do contribuinte: Base: 100 Pedido: 123 Obs Fim"));

    // 3. Com --keep-escapes: mantém escapes literais intactos.
    let out_keep = Command::new(bin)
        .args(["-catr", "--collapse-spaces", "-k", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_keep.path())
        .output()
        .expect("executar --keep-escapes");
    assert!(
        out_keep.status.success(),
        "falhou: {}",
        String::from_utf8_lossy(&out_keep.stderr)
    );
    let csv_keep = fs::read_to_string(dir_keep.path().join("documentos_fiscais-nfes.csv")).unwrap();
    assert!(csv_keep.contains(r"Base: 100\nPedido: 123\tObs\r\nFim\n"));
}
