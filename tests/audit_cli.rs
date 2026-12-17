//! Testes de integracao e regressao para os subcomandos e flags de `read-xml audit`.
//! Todos os documentos, CNPJs e chaves utilizados sao estritamente ficticios.

use std::fs::{self, File};
use std::io::Write;
use std::process::Command;
use zip::write::SimpleFileOptions;

fn nfe_multi_item_xml(chave: &str, v_prod1: &str, v_prod2: &str, v_nf: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
  <NFe>
    <infNFe Id="NFe{chave}" versao="4.00">
      <ide><nNF>123</nNF><serie>2</serie><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>0</tpNF></ide>
      <emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA MODELO SA</xNome><CRT>3</CRT></emit>
      <dest><CNPJ>22222222000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <det nItem="1">
        <prod><xProd>PRODUTO FICTICIO   DUPLO</xProd><NCM>09012100</NCM><CFOP>1411</CFOP><vProd>{v_prod1}</vProd></prod>
        <imposto>
          <ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>{v_prod1}</vBC><pICMS>18.00</pICMS><vICMS>18.00</vICMS></ICMS00></ICMS>
          <PIS><PISNT><CST>07</CST></PISNT></PIS>
          <COFINS><COFINSNT><CST>07</CST></COFINSNT></COFINS>
        </imposto>
      </det>
      <det nItem="2">
        <prod><xProd>SEGUNDO ITEM FICTICIO</xProd><NCM>21011200</NCM><CFOP>1411</CFOP><vProd>{v_prod2}</vProd></prod>
        <imposto>
          <ICMS><ICMS40><orig>0</orig><CST>40</CST></ICMS40></ICMS>
          <PIS><PISNT><CST>07</CST></PISNT></PIS>
          <COFINS><COFINSNT><CST>07</CST></COFINSNT></COFINS>
        </imposto>
      </det>
      <total><ICMSTot><vProd>{v_nf}</vProd><vNF>{v_nf}</vNF></ICMSTot></total>
      <transp><modFrete>0</modFrete></transp>
    </infNFe>
  </NFe>
  <protNFe versao="4.00"><infProt><chNFe>{chave}</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#
    )
}

fn cte_xml(chave: &str, nfes: &[&str], ctes_ant: &[&str]) -> String {
    let inf_nfes: String = nfes
        .iter()
        .map(|k| format!("<infNFe><chave>{k}</chave></infNFe>"))
        .collect();
    let doc_ant = if ctes_ant.is_empty() {
        String::new()
    } else {
        let eles: String = ctes_ant
            .iter()
            .map(|k| format!("<idDocAntEle><chCTe>{k}</chCTe></idDocAntEle>"))
            .collect();
        format!(
            "<docAnt><emiDocAnt><CNPJ>11111111000191</CNPJ><xNome>EMIT</xNome><idDocAnt>{eles}</idDocAnt></emiDocAnt></docAnt>"
        )
    };

    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
  <CTe>
    <infCte Id="CTe{chave}" versao="4.00">
      <ide><CFOP>5352</CFOP><nCT>10</nCT><serie>1</serie><dhEmi>2026-01-10T10:00:00-03:00</dhEmi>
        <UFIni>SP</UFIni><xMunIni>SAO PAULO</xMunIni><UFFim>SP</UFFim><xMunFim>CAMPINAS</xMunFim>
        <toma3><toma>3</toma></toma3>
      </ide>
      <emit><CNPJ>11111111000191</CNPJ><xNome>TRANSPORTADORA MODELO LTDA</xNome><CRT>3</CRT></emit>
      <rem><CNPJ>22222222000191</CNPJ><xNome>REMETENTE MODELO LTDA</xNome></rem>
      <dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
      <vPrest><vTPrest>250.00</vTPrest><vRec>250.00</vRec></vPrest>
      <imp><ICMS><ICMS00><CST>00</CST><vBC>250.00</vBC><pICMS>12.00</pICMS><vICMS>30.00</vICMS></ICMS00></ICMS></imp>
      <infCTeNorm><infDoc>{inf_nfes}</infDoc>{doc_ant}</infCTeNorm>
    </infCte>
  </CTe>
  <protCTe versao="4.00"><infProt><chCTe>{chave}</chCTe><cStat>100</cStat></infProt></protCTe>
</cteProc>"#
    )
}

#[test]
fn test_audit_flags_diretas_csv_xml_tokens_e_exibicao_xml() {
    let dir_xml = tempfile::tempdir().unwrap();
    let dir_work = tempfile::tempdir().unwrap();
    let k_nfe = "35260111111111000191550020000001231000000123";
    fs::write(
        dir_xml.path().join(format!("{k_nfe}_NFe.xml")),
        nfe_multi_item_xml(k_nfe, "100.00", "50.00", "150.00"),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_read-xml");
    let com = Command::new(bin)
        .args(["-catr", "--collapse-spaces", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_work.path())
        .output()
        .unwrap();
    assert!(com.status.success());

    // 1. Flags diretas: -k CHAVE -c DIR -x DIR --mostrar-xml
    let out_direct = Command::new(bin)
        .args(["-t", "audit", "-k", k_nfe, "-c"])
        .arg(dir_work.path())
        .arg("-x")
        .arg(dir_xml.path())
        .args(["--collapse-spaces", "--mostrar-xml"])
        .output()
        .unwrap();
    assert!(
        out_direct.status.success(),
        "audit direto falhou:\n{}\n{}",
        String::from_utf8_lossy(&out_direct.stdout),
        String::from_utf8_lossy(&out_direct.stderr)
    );
    let stdout_d = String::from_utf8_lossy(&out_direct.stdout);
    let stderr_d = String::from_utf8_lossy(&out_direct.stderr);
    assert!(stdout_d.contains("Versao: 4.00"));
    assert!(stdout_d.contains("Item 0 (totalizador)"));
    assert!(stdout_d.contains("Tags XML do item"));
    assert!(stdout_d.contains("<vNF>150.00</vNF>"));
    assert!(stdout_d.contains("✅ sem divergencias"));
    assert!(stderr_d.contains("Elapsed time:"));

    // 2. Sintaxe `audit chave CHAVE csv DIR xml DIR --mostrar-xml-completo`
    let out_tokens = Command::new(bin)
        .args(["audit", "chave", k_nfe, "csv"])
        .arg(dir_work.path())
        .arg("xml")
        .arg(dir_xml.path())
        .args(["--collapse-spaces", "--mostrar-xml-completo"])
        .output()
        .unwrap();
    assert!(out_tokens.status.success());
    let stdout_t = String::from_utf8_lossy(&out_tokens.stdout);
    assert!(stdout_t.contains("XML original completo (fonte da verdade)"));
    assert!(stdout_t.contains("xmlns=\"http://www.portalfiscal.inf.br/nfe\""));

    // 2b. Exemplos (-X) na raiz e em audit
    let out_ex_root = Command::new(bin).arg("-X").output().unwrap();
    assert!(out_ex_root.status.success());
    let ex_root = String::from_utf8_lossy(&out_ex_root.stdout);
    assert!(ex_root.contains("EXEMPLOS TIPICOS E COMPLETOS DE USO"));
    assert!(ex_root.contains("cruzamento-fiscal"));

    let out_ex_audit = Command::new(bin).args(["audit", "-X"]).output().unwrap();
    assert!(out_ex_audit.status.success());
    assert!(
        String::from_utf8_lossy(&out_ex_audit.stdout)
            .contains("EXEMPLOS TIPICOS E COMPLETOS DE AUDITORIA")
    );

    // 3. --inspecionar-xml sem CSV
    let out_inspect = Command::new(bin)
        .args(["audit", "-k", k_nfe, "-x"])
        .arg(dir_xml.path())
        .arg("--inspecionar-xml")
        .output()
        .unwrap();
    assert!(out_inspect.status.success());
    assert!(String::from_utf8_lossy(&out_inspect.stdout).contains(&format!("NFe{k_nfe}")));

    // 4. Divergencia + --primeiro-divergente + --resumo-colunas + --salvar-divergencias
    let csv_path = dir_work.path().join("documentos_fiscais-nfes.csv");
    let csv_bad_path = dir_work.path().join("nfes_divergente.csv");
    let div_out_path = dir_work.path().join("chaves_divergentes.txt");
    let bad_csv = fs::read_to_string(&csv_path)
        .unwrap()
        .replace("SEGUNDO ITEM FICTICIO", "ITEM ADULTERADO");
    fs::write(&csv_bad_path, bad_csv).unwrap();

    let out_bad = Command::new(bin)
        .args(["audit", "-k", k_nfe, "-c"])
        .arg(&csv_bad_path)
        .arg("-x")
        .arg(dir_xml.path())
        .args([
            "--primeiro-divergente",
            "--resumo-colunas",
            "--salvar-divergencias",
        ])
        .arg(&div_out_path)
        .output()
        .unwrap();
    assert!(!out_bad.status.success());
    let bad_stdout = String::from_utf8_lossy(&out_bad.stdout);
    assert!(bad_stdout.contains("❌ DIVERGENTE"));
    assert!(bad_stdout.contains("Resumo por coluna divergente:"));
    assert!(bad_stdout.contains("NFe.descricao"));
    assert_eq!(fs::read_to_string(&div_out_path).unwrap().trim(), k_nfe);

    // 5. CSV bruto (-cat, sem -r): nao deve exigir Item 0 sintetico
    let dir_raw = tempfile::tempdir().unwrap();
    let gen_raw = Command::new(bin)
        .args(["-cat", "--collapse-spaces", "-p"])
        .arg(dir_xml.path())
        .current_dir(dir_raw.path())
        .output()
        .unwrap();
    assert!(gen_raw.status.success());
    let audit_raw = Command::new(bin)
        .args(["audit", "-k", k_nfe, "-c"])
        .arg(dir_raw.path())
        .arg("-x")
        .arg(dir_xml.path())
        .arg("--collapse-spaces")
        .output()
        .unwrap();
    assert!(
        audit_raw.status.success(),
        "audit em CSV bruto multi-item falhou:\n{}\n{}",
        String::from_utf8_lossy(&audit_raw.stdout),
        String::from_utf8_lossy(&audit_raw.stderr)
    );
}

#[test]
fn test_audit_cte_em_zip_grafo_e_amostra() {
    let dir_zip = tempfile::tempdir().unwrap();
    let dir_work = tempfile::tempdir().unwrap();

    let k_nfe = "35260122222222000191550010000000101000000101";
    let k_cte_1 = "35260111111111000191570010000000011000000011";
    let k_cte_2 = "35260111111111000191570010000000021000000022";

    let zip_path = dir_zip.path().join("lote_teste.zip");
    {
        let file = File::create(&zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zw.start_file(format!("NFE/{k_nfe}_NFe.xml"), opts).unwrap();
        zw.write_all(nfe_multi_item_xml(k_nfe, "80.00", "20.00", "100.00").as_bytes())
            .unwrap();

        zw.start_file(format!("CTE/{k_cte_1}_CTe.xml"), opts)
            .unwrap();
        zw.write_all(cte_xml(k_cte_1, &[k_nfe], &[]).as_bytes())
            .unwrap();

        zw.start_file(format!("CTE/{k_cte_2}_CTe.xml"), opts)
            .unwrap();
        zw.write_all(cte_xml(k_cte_2, &[], &[k_cte_1]).as_bytes())
            .unwrap();
        zw.finish().unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_read-xml");
    let com = Command::new(bin)
        .args(["-catr", "-p"])
        .arg(&zip_path)
        .current_dir(dir_work.path())
        .output()
        .unwrap();
    assert!(com.status.success());

    // Grafo direto via `audit -g -c DIR -x ZIP`
    let audit_graph = Command::new(bin)
        .args(["audit", "-g", "-k", k_cte_2, "-c"])
        .arg(dir_work.path())
        .arg("-x")
        .arg(&zip_path)
        .output()
        .unwrap();
    assert!(
        audit_graph.status.success(),
        "audit grafo falhou:\n{}\n{}",
        String::from_utf8_lossy(&audit_graph.stdout),
        String::from_utf8_lossy(&audit_graph.stderr)
    );
    let out_g = String::from_utf8_lossy(&audit_graph.stdout);
    assert!(out_g.contains("Grafo DSU: 1 NFes + 1 CTes"));
    assert!(out_g.contains("✅ sem divergencias"));

    // Amostra direta via `audit -a 1 -s 1973 -z 2 -t nfe -c DIR -x ZIP`
    let audit_sample = Command::new(bin)
        .args([
            "audit", "-a", "1", "-s", "1973", "-z", "2", "-t", "nfe", "-c",
        ])
        .arg(dir_work.path())
        .arg("-x")
        .arg(&zip_path)
        .output()
        .unwrap();
    assert!(
        audit_sample.status.success(),
        "audit amostra falhou:\n{}\n{}",
        String::from_utf8_lossy(&audit_sample.stdout),
        String::from_utf8_lossy(&audit_sample.stderr)
    );
}

#[test]
fn test_paridade_memoria_vs_out_of_core_com_cte_cancelado_no_grafo() {
    let dir_zip = tempfile::tempdir().unwrap();
    let dir_mem = tempfile::tempdir().unwrap();
    let dir_ooc = tempfile::tempdir().unwrap();

    let k_nfe = "35260122222222000191550010000000101000000101";
    let k_cte_1 = "35260111111111000191570010000000011000000011";
    let k_cte_2 = "35260111111111000191570010000000021000000022";
    let k_cte_canc = "35260111111111000191570010000000031000000033";

    let zip_path = dir_zip.path().join("lote_cancelado.zip");
    {
        let file = File::create(&zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();

        zw.start_file(format!("NFE/{k_nfe}_NFe.xml"), opts).unwrap();
        zw.write_all(nfe_multi_item_xml(k_nfe, "80.00", "20.00", "100.00").as_bytes())
            .unwrap();

        zw.start_file(format!("CTE/{k_cte_1}_CTe.xml"), opts)
            .unwrap();
        zw.write_all(cte_xml(k_cte_1, &[k_nfe], &[]).as_bytes())
            .unwrap();

        zw.start_file(format!("CTE/{k_cte_2}_CTe.xml"), opts)
            .unwrap();
        zw.write_all(cte_xml(k_cte_2, &[], &[k_cte_1]).as_bytes())
            .unwrap();

        // CT-e cancelado que referencia o mesmo k_cte_1 via docAnt:
        // nao deve vazar para os CT-es validos nem para a NF-e.
        let cte_canc_xml = cte_xml(k_cte_canc, &[], &[k_cte_1])
            .replace("<cStat>100</cStat>", "<cStat>101</cStat>");
        zw.start_file(format!("CTE/{k_cte_canc}_CTe.xml"), opts)
            .unwrap();
        zw.write_all(cte_canc_xml.as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_read-xml");
    let out_mem = Command::new(bin)
        .args(["-catr", "--collapse-spaces", "-p"])
        .arg(&zip_path)
        .current_dir(dir_mem.path())
        .output()
        .unwrap();
    assert!(
        out_mem.status.success(),
        "catr falhou: {}",
        String::from_utf8_lossy(&out_mem.stderr)
    );

    let out_ooc = Command::new(bin)
        .args(["-catrb", "--collapse-spaces", "-p"])
        .arg(&zip_path)
        .current_dir(dir_ooc.path())
        .output()
        .unwrap();
    assert!(
        out_ooc.status.success(),
        "catrb falhou: {}",
        String::from_utf8_lossy(&out_ooc.stderr)
    );

    for csv_name in ["documentos_fiscais-ctes.csv", "documentos_fiscais-nfes.csv"] {
        let mem_csv = fs::read_to_string(dir_mem.path().join(csv_name)).unwrap();
        let ooc_csv = fs::read_to_string(dir_ooc.path().join(csv_name)).unwrap();
        assert_eq!(
            mem_csv, ooc_csv,
            "Divergencia entre -catr e -catrb em {csv_name}"
        );
    }

    let ctes_csv = fs::read_to_string(dir_mem.path().join("documentos_fiscais-ctes.csv")).unwrap();
    let row_cte_2 = ctes_csv
        .lines()
        .find(|line| line.contains(&format!(";{k_cte_2};")))
        .expect("linha do k_cte_2 no CSV");
    assert!(
        !row_cte_2.contains(k_cte_canc),
        "CT-e cancelado vazou para o CT-e valido {k_cte_2}: {row_cte_2}"
    );

    let audit_out = Command::new(bin)
        .args(["audit", "-g", "-k", k_cte_2, "-c"])
        .arg(dir_mem.path())
        .arg("-x")
        .arg(&zip_path)
        .output()
        .unwrap();
    assert!(
        audit_out.status.success(),
        "audit -g falhou:\n{}\n{}",
        String::from_utf8_lossy(&audit_out.stdout),
        String::from_utf8_lossy(&audit_out.stderr)
    );
}
