//! Regressão (Mandamentos 11/12): -e reporta ausências declaradas em todos os
//! modelos (55/65/57/64/67) com paridade estrita entre memória e out-of-core.
use std::fs::{self, File};
use std::io::Write;
use std::process::Command;
use zip::write::SimpleFileOptions;

#[test]
fn test_e_reporta_65_64_ausentes_com_paridade_mem_ooc() {
    let dir_zip = tempfile::tempdir().unwrap();
    let k_cte = "35260111111111000191570010000000011000000011";
    let k_nfe55 = "35260122222222000191550010000000101000000101";
    let k_nfce65 = "35260122222222000191650010000000201000000202";
    let k_gtve64 = "35260111111111000191640010000000031000000033";

    let cte = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
<CTe><infCte Id="CTe{k_cte}" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>1</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi>
<UFIni>SP</UFIni><xMunIni>SAO PAULO</xMunIni><UFFim>SP</UFFim><xMunFim>CAMPINAS</xMunFim>
<toma3><toma>3</toma></toma3></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>TRANSPORTADORA MODELO LTDA</xNome><CRT>3</CRT></emit>
<dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
<vPrest><vTPrest>250.00</vTPrest><vRec>250.00</vRec></vPrest>
<imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
<infCTeNorm><infDoc>
<infNFe><chave>{k_nfe55}</chave></infNFe>
<infNFe><chave>{k_nfce65}</chave></infNFe>
</infDoc></infCTeNorm>
<infCteComp><chCTe>{k_gtve64}</chCTe></infCteComp>
</infCte></CTe>
<protCTe versao="4.00"><infProt><chCTe>{k_cte}</chCTe><cStat>100</cStat></infProt></protCTe>
</cteProc>"#
    );

    let zip_path = dir_zip.path().join("lote.zip");
    {
        let file = File::create(&zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        zw.start_file(format!("CTE/{k_cte}_CTe.xml"), SimpleFileOptions::default())
            .unwrap();
        zw.write_all(cte.as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_read-xml");
    let mut saidas = Vec::new();
    for args in [["-catr", "-e", "-p"], ["-catrb", "-e", "-p"]] {
        let work = tempfile::tempdir().unwrap();
        let out = Command::new(bin)
            .args(args)
            .arg(&zip_path)
            .current_dir(work.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(stdout.contains("1 CTe não encontrado:"), "{stdout}");
        assert!(
            stdout.contains(k_gtve64),
            "GTV-e 64 ausente não reportada:\n{stdout}"
        );
        assert!(stdout.contains("2 NFes não encontrados:"), "{stdout}");
        assert!(
            stdout.contains(k_nfe55) && stdout.contains(k_nfce65),
            "NFC-e 65 ausente não reportada:\n{stdout}"
        );
        let csv = fs::read_to_string(work.path().join("documentos_fiscais-ctes.csv")).unwrap();
        assert!(csv.contains(k_cte));
        saidas.push(stdout);
    }
    assert_eq!(
        saidas[0], saidas[1],
        "paridade -e memória vs out-of-core quebrada"
    );
}
