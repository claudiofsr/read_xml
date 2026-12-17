//! Testes de integracao para verificacao nao destrutiva de DVs
//! (`--dv-chaves`, `--dv-cnpjs`, `--dv-cpfs`, `--sem-dv`). Todos os dados sao ficticios.

use read_xml::calcular_dv;
use std::fs;
use std::process::Command;

fn chave_com_dv_valido(modelo: &str, cnpj14: &str, n: u32) -> String {
    let corpo = format!("352601{cnpj14}{modelo}{n:021}");
    let dv = calcular_dv(&corpo).unwrap();
    format!("{corpo}{dv}")
}

fn nfe_xml(chave: &str, emit_cnpj: &str, dest_cpf: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
  <NFe>
    <infNFe Id="NFe{chave}" versao="4.00">
      <ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
      <emit><CNPJ>{emit_cnpj}</CNPJ><xNome>EMPRESA FICTICIA LTDA</xNome><CRT>3</CRT></emit>
      <dest><CPF>{dest_cpf}</CPF><xNome>CLIENTE FICTICIO</xNome></dest>
      <det nItem="1">
        <prod><xProd>PRODUTO FICTICIO</xProd><NCM>84713019</NCM><CFOP>5102</CFOP><vProd>100.00</vProd></prod>
        <imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto>
      </det>
      <total><ICMSTot><vProd>100.00</vProd><vNF>100.00</vNF></ICMSTot></total>
      <transp><modFrete>0</modFrete></transp>
    </infNFe>
  </NFe>
  <protNFe versao="4.00"><infProt><chNFe>{chave}</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#
    )
}

#[test]
fn dv_valido_reporta_ok_e_invalido_reporta_sem_alterar_csv_nem_quebrar_paridade() {
    let bin = env!("CARGO_BIN_EXE_read-xml");

    let dir_ok = tempfile::tempdir().unwrap();
    let work_ok = tempfile::tempdir().unwrap();
    let k_ok = chave_com_dv_valido("55", "11222333000181", 1);
    fs::write(
        dir_ok.path().join("ok.xml"),
        nfe_xml(&k_ok, "11222333000181", "12345678909"),
    )
    .unwrap();

    let out_ok = Command::new(bin)
        .args(["-catr", "-p"])
        .arg(dir_ok.path())
        .current_dir(work_ok.path())
        .output()
        .unwrap();
    assert!(out_ok.status.success());
    let err_ok = String::from_utf8_lossy(&out_ok.stderr);
    assert!(
        err_ok.contains("Digitos Verificadores   : OK"),
        "esperado DV OK em stderr:\n{err_ok}"
    );

    let dir_bad = tempfile::tempdir().unwrap();
    let work_mem = tempfile::tempdir().unwrap();
    let work_ooc = tempfile::tempdir().unwrap();
    let ultimo = if k_ok.ends_with('0') { '1' } else { '0' };
    let k_bad = format!("{}{ultimo}", &k_ok[..43]);
    fs::write(
        dir_bad.path().join("bad.xml"),
        nfe_xml(&k_bad, "11222333000180", "12345678900"),
    )
    .unwrap();

    let out_mem = Command::new(bin)
        .args(["-catr", "-p"])
        .arg(dir_bad.path())
        .current_dir(work_mem.path())
        .output()
        .unwrap();
    let out_ooc = Command::new(bin)
        .args(["-catrb", "-p"])
        .arg(dir_bad.path())
        .current_dir(work_ooc.path())
        .output()
        .unwrap();
    assert!(out_mem.status.success());
    assert!(out_ooc.status.success());

    for out in [&out_mem, &out_ooc] {
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("Digitos Verificadores (DV) invalidos detectados"));
        assert!(err.contains("Chaves proprias       : 1 invalida(s)"));
        assert!(err.contains("CNPJs                 : 1 invalido(s)"));
        assert!(err.contains("CPFs                  : 1 invalido(s)"));
    }

    let csv_mem = fs::read_to_string(work_mem.path().join("documentos_fiscais-nfes.csv")).unwrap();
    let csv_ooc = fs::read_to_string(work_ooc.path().join("documentos_fiscais-nfes.csv")).unwrap();
    assert_eq!(csv_mem, csv_ooc, "paridade -catr vs -catrb quebrada");
    assert!(
        csv_mem.contains(&k_bad) && csv_mem.contains("11.222.333/0001-80"),
        "CSV deve preservar fielmente os dados do XML mesmo com DV invalido"
    );

    // --sem-dv desativa todas as verificacoes
    let work_sem = tempfile::tempdir().unwrap();
    let out_sem = Command::new(bin)
        .args(["-catr", "--sem-dv", "-p"])
        .arg(dir_bad.path())
        .current_dir(work_sem.path())
        .output()
        .unwrap();
    assert!(out_sem.status.success());
    let err_sem = String::from_utf8_lossy(&out_sem.stderr);
    assert!(!err_sem.contains("Digitos Verificadores"));

    // Flags individuais =false tambem suprimem suas respectivas categorias
    let work_ind = tempfile::tempdir().unwrap();
    let out_ind = Command::new(bin)
        .args([
            "-catr",
            "--dv-chaves=false",
            "--dv-cnpjs=false",
            "--dv-cpfs=false",
            "-p",
        ])
        .arg(dir_bad.path())
        .current_dir(work_ind.path())
        .output()
        .unwrap();
    assert!(out_ind.status.success());
    assert!(!String::from_utf8_lossy(&out_ind.stderr).contains("Digitos Verificadores"));

    // read-xml audit sinaliza DV invalido e obedece --sem-dv
    let audit_bad = Command::new(bin)
        .args(["audit", "-k", &k_bad, "-c"])
        .arg(work_mem.path())
        .arg("-x")
        .arg(dir_bad.path())
        .output()
        .unwrap();
    assert!(audit_bad.status.success());
    assert!(
        String::from_utf8_lossy(&audit_bad.stdout)
            .contains("Digito Verificador (DV) invalido no XML")
    );

    let audit_sem = Command::new(bin)
        .args(["audit", "-k", &k_bad, "-c"])
        .arg(work_mem.path())
        .arg("-x")
        .arg(dir_bad.path())
        .arg("--sem-dv")
        .output()
        .unwrap();
    assert!(audit_sem.status.success());
    assert!(
        !String::from_utf8_lossy(&audit_sem.stdout)
            .contains("Digito Verificador (DV) invalido no XML")
    );
}
