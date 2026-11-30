//! Testes de estrita obediência à legislação tributária federal vigente em novembro de 2026:
//! - LC 87/1996 (art. 13, § 1º), Lei 10.833/2003 (art. 1º, § 3º, V, "a"), RIPI art. 190, § 1º;
//! - Ajuste SINIEF 07/2005, MOC 7.0 (W07-10/W16-10, indTot=0, tpOp=2);
//! - LC 214/2025, Decreto 12.955/2026, Ato Conjunto RFB/CGIBS nº 1/2025;
//! - NT 2023.004 v1.20, NT 2025.002-RTC v1.53, NT 2026.005 v1.00, NT 2026.008 v1.01 (NFe);
//! - NT 2026.001, NT 2026.002, NT 2026.004 v1.01, NT 2026.005 v1.00 (CTe);
//! - EFD-Contribuições Tabela 4.3.7 (ADE Cofis nº 34/2010).

use read_xml::{
    InfoReceita, ReceitaXlsx, cte::CteProc, ctes_to_receita, lookup_natureza_bc_desc, nfe::NfeProc,
    nfes_to_receita,
};

#[test]
fn test_lei_w16_10_ind_tot_zero_e_deducao_condicional() {
    // Item 1: indTot=1 com frete, seguro, vOutro, IPI, PISST(indSoma=1), COFINSST(indSoma=0)
    //         e vICMSDeson com indDeduzDeson=0 (NÃO deduz).
    // Item 2: indTot=0 (brinde/remessa simbólica) -> vProd não compõe vNF.
    // Item 3: indTot=1 com vICMSDeson e indDeduzDeson=1 (DEDUZ).
    let xml = r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe35261111111111000191550010000010011000010011" versao="4.00">
<ide><nNF>1001</nNF><dhEmi>2026-11-15T10:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>INDUSTRIA EXEMPLO LTDA</xNome><CRT>3</CRT></emit>
<det nItem="1">
  <prod><xProd>PRODUTO A</xProd><NCM>84713019</NCM><CFOP>5101</CFOP><vProd>1000.00</vProd><vFrete>50.00</vFrete><vSeg>10.00</vSeg><vOutro>5.00</vOutro><vDesc>20.00</vDesc><indTot>1</indTot></prod>
  <imposto>
    <ICMS><ICMS20><orig>0</orig><CST>20</CST><vBC>800.00</vBC><pICMS>18.00</pICMS><vICMS>144.00</vICMS><vICMSDeson>36.00</vICMSDeson><indDeduzDeson>0</indDeduzDeson></ICMS20></ICMS>
    <IPI><cEnq>999</cEnq><IPITrib><CST>50</CST><vIPI>100.00</vIPI></IPITrib></IPI>
    <PISST><vPIS>12.00</vPIS><indSomaPISST>1</indSomaPISST></PISST>
    <COFINSST><vCOFINS>55.00</vCOFINS><indSomaCOFINSST>0</indSomaCOFINSST></COFINSST>
  </imposto>
</det>
<det nItem="2">
  <prod><xProd>BRINDE SIMBOLICO</xProd><NCM>49111090</NCM><CFOP>5910</CFOP><vProd>250.00</vProd><indTot>0</indTot></prod>
  <imposto><ICMS><ICMS40><orig>0</orig><CST>40</CST></ICMS40></ICMS></imposto>
</det>
<det nItem="3">
  <prod><xProd>PRODUTO B DESONERADO</xProd><NCM>84713019</NCM><CFOP>5101</CFOP><vProd>500.00</vProd><indTot>1</indTot></prod>
  <imposto>
    <ICMS><ICMS40><orig>0</orig><CST>40</CST><vICMSDeson>60.00</vICMSDeson><indDeduzDeson>1</indDeduzDeson></ICMS40></ICMS>
  </imposto>
</det>
<total><ICMSTot><vProd>1500.00</vProd><vDesc>20.00</vDesc><vICMSDeson>60.00</vICMSDeson><vFrete>50.00</vFrete><vSeg>10.00</vSeg><vOutro>5.00</vOutro><vIPI>100.00</vIPI><vNF>1597.00</vNF></ICMSTot></total>
<transp><modFrete>0</modFrete></transp>
</infNFe></NFe>
<protNFe versao="4.00"><infProt><chNFe>35261111111111000191550010000010011000010011</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#;

    let proc: NfeProc = quick_xml::de::from_str(xml).expect("parse NF-e");
    let rows = nfes_to_receita(&proc.get_infos(), false);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].numero_item.num(), Some(0));
    assert_eq!(rows[0].valor_total.num(), Some(1597.0));
    // Item 1: 1000 - 20 + 50 + 10 + 5 + 100 + 12 = 1157.00
    assert_eq!(rows[1].valor_nota_proporcional.num(), Some(1157.0));
    // Item 2: indTot=0 -> contribuição ao total = 0.00, mantendo v_prod original no domínio
    assert_eq!(rows[2].valor_nota_proporcional.num(), Some(0.0));
    // Item 3: 500 - 60 = 440.00
    assert_eq!(rows[3].valor_nota_proporcional.num(), Some(440.0));
}

#[test]
fn test_lei_vb01_20_faturamento_direto_veiculos_novos_exclui_st() {
    // Regra VB01-20 / W16-10 Exceção 1: quando veicProd/tpOp == 2 (faturamento direto),
    // vICMSST e vFCPST destacados NÃO somam no valor total do item nem em vNF.
    let xml = r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe35261111111111000191550010000010031000010033" versao="4.00">
<ide><nNF>1003</nNF><dhEmi>2026-11-18T11:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>MONTADORA EXEMPLO SA</xNome><CRT>3</CRT></emit>
<det nItem="1">
  <prod><xProd>VEICULO MODELO</xProd><NCM>87032210</NCM><CFOP>6101</CFOP><vProd>80000.00</vProd><indTot>1</indTot><veicProd><tpOp>2</tpOp><chassi>9BWZZZ377VT004251</chassi></veicProd></prod>
  <imposto>
    <ICMS><ICMS10><orig>0</orig><CST>10</CST><vBC>80000.00</vBC><pICMS>12.00</pICMS><vICMS>9600.00</vICMS><vBCST>90000.00</vBCST><pICMSST>18.00</pICMSST><vICMSST>6600.00</vICMSST><vFCPST>900.00</vFCPST></ICMS10></ICMS>
  </imposto>
</det>
<det nItem="2">
  <prod><xProd>FRETE ACESSORIO</xProd><NCM>87089990</NCM><CFOP>6102</CFOP><vProd>1000.00</vProd><indTot>1</indTot></prod>
  <imposto><ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>1000.00</vBC><pICMS>12.00</pICMS><vICMS>120.00</vICMS></ICMS00></ICMS></imposto>
</det>
<total><ICMSTot><vProd>81000.00</vProd><vST>6600.00</vST><vFCPST>900.00</vFCPST><vNF>81000.00</vNF></ICMSTot></total>
<transp><modFrete>0</modFrete></transp>
</infNFe></NFe>
<protNFe versao="4.00"><infProt><chNFe>35261111111111000191550010000010031000010033</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#;

    let proc: NfeProc = quick_xml::de::from_str(xml).expect("parse NF-e tpOp=2");
    let rows = nfes_to_receita(&proc.get_infos(), false);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].valor_nota_proporcional.num(), Some(80000.0));
    assert_eq!(rows[1].icms_st_valor.num(), Some(6600.0));
    assert_eq!(rows[2].valor_nota_proporcional.num(), Some(1000.0));
}

#[test]
fn test_lei_2026_ibs_cbs_is_nao_integram_vnf_e_nt_2026_008() {
    // Em 2025/2026 (Exceção 1 da NT 2025.002 v1.53 e NT 2026.008 v1.01):
    // IBS, CBS e IS não somam em vItem/vNF e vProd não os embute;
    // vProdLiq / vProdLiqTot / gTribSN / ICMSPrevistoPagtoAntecip são suportados.
    let xml = r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe35261111111111000191550010000010021000010022" versao="4.00">
<ide><nNF>1002</nNF><dhEmi>2026-11-20T12:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA RTC 2026 LTDA</xNome><CRT>3</CRT><tpRegimeIBSCBS>1</tpRegimeIBSCBS></emit>
<det nItem="1">
  <prod><xProd>ITEM RTC</xProd><NCM>85171300</NCM><CFOP>5102</CFOP><vProd>1000.00</vProd><vUnComLiq>800.00</vUnComLiq><vProdLiq>800.00</vProdLiq><cAtivSN>1</cAtivSN><indTot>1</indTot></prod>
  <imposto>
    <ICMS><ICMS00><orig>0</orig><CST>00</CST><vBC>1000.00</vBC><pICMS>18.00</pICMS><vICMS>180.00</vICMS></ICMS00></ICMS>
    <IBSCBS><CST>000</CST><cClassTrib>000001</cClassTrib><gIBSCBS><vBC>820.00</vBC><vIBS>0.82</vIBS><gCBS><pCBS>0.90</pCBS><vCBS>7.38</vCBS></gCBS></gIBSCBS></IBSCBS>
    <IS><CSTIS>000</CSTIS><cClassTribIS>000001</cClassTribIS><vBCIS>820.00</vBCIS><pIS>1.00</pIS><vIS>8.20</vIS></IS>
  </imposto>
  <vItem>1000.00</vItem>
</det>
<total>
  <vProdLiqTot>800.00</vProdLiqTot>
  <ICMSTot><vProd>1000.00</vProd><vNF>1000.00</vNF></ICMSTot>
  <ISTot><vIS>8.20</vIS></ISTot>
  <IBSCBSTot><vBCIBSCBS>820.00</vBCIBSCBS><gIBS><vIBS>0.82</vIBS></gIBS><gCBS><vCBS>7.38</vCBS></gCBS></IBSCBSTot>
  <vNFTot>1000.00</vNFTot>
</total>
<transp><modFrete>9</modFrete></transp>
</infNFe></NFe>
<protNFe versao="4.00"><infProt><chNFe>35261111111111000191550010000010021000010022</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#;

    let proc: NfeProc = quick_xml::de::from_str(xml).expect("parse NF-e RTC 2026");
    let rows = nfes_to_receita(&proc.get_infos(), false);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].valor_total.num(), Some(1000.0));
    assert_eq!(rows[0].valor_nota_proporcional.num(), Some(1000.0));
    assert_eq!(rows[0].icms_valor.num(), Some(180.0));
    let xlsx = ReceitaXlsx::from(&rows[0]);
    assert!(xlsx.dia_emissao.0.is_some());
}

#[test]
fn test_lei_efd_tabela_4_3_7_somente_csts_geradores_de_credito() {
    // CSTs 50..=56 (créditos básicos) e 60..=66 (créditos presumidos) geram Natureza BC em CFOPs válidos.
    for cst in ["50", "53", "56", "60", "64", "66"] {
        assert_eq!(
            lookup_natureza_bc_desc("1202", cst),
            Some("Devolução de Vendas Sujeitas à Incidência Não-Cumulativa")
        );
    }
    // CSTs sem direito a crédito ou de saída NÃO podem inferir Natureza BC mesmo em CFOP de devolução.
    for cst in ["01", "06", "07", "49", "67", "70", "73", "98", "99"] {
        assert_eq!(lookup_natureza_bc_desc("1202", cst), None);
    }
}

#[test]
fn test_lei_cte_nt_2026_001_002_004_005_tipos_nativos() {
    let xml = r#"<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
<CTe><infCte Id="CTe35261111111111000191570010000020011000020011" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>2001</nCT><dhEmi>2026-11-20T09:00:00-03:00</dhEmi><UFIni>SP</UFIni><xMunIni>SAO PAULO</xMunIni><UFFim>MG</UFFim><xMunFim>BELO HORIZONTE</xMunFim><toma3><toma>3</toma></toma3><gMultaJuros><chCTeRef>35261011111111000191570010000019991000019991</chCTeRef></gMultaJuros></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>TRANSPORTADORA RTC LTDA</xNome><CRT>3</CRT><tpRegimeIBSCBS>1</tpRegimeIBSCBS></emit>
<rem><CNPJ>22222222000191</CNPJ><xNome>REMETENTE TESTE</xNome><enderReme><xMun>SAO PAULO</xMun><UF>SP</UF></enderReme></rem>
<dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO TESTE</xNome></dest>
<vPrest><vTPrest>500.00</vTPrest><vRec>500.00</vRec><vTPrestLiq>440.00</vTPrestLiq></vPrest>
<imp><ICMS><ICMS00><CST>00</CST><vBC>500.00</vBC><pICMS>12.00</pICMS><vICMS>60.00</vICMS></ICMS00></ICMS><vTotDFe>500.00</vTotDFe></imp>
<pgtoVinc><pgto nPag="1"><idTransacao>TX99</idTransacao><tpMeioPgto>17</tpMeioPgto><CNPJReceb>11111111000191</CNPJReceb></pgto></pgtoVinc>
</infCte></CTe>
<protCTe versao="4.00"><infProt><chCTe>35261111111111000191570010000020011000020011</chCTe><cStat>100</cStat></infProt></protCTe>
</cteProc>"#;

    let proc: CteProc = quick_xml::de::from_str(xml).expect("parse CTe RTC 2026");
    let rows: Vec<InfoReceita> = ctes_to_receita(&[proc.get_info()], false);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].crt.num(), Some(3));
    assert_eq!(rows[0].numero_nota.num(), Some(2001));
    assert_eq!(rows[0].codigo_cfop.num(), Some(5352));
    assert_eq!(rows[0].valor_total.num(), Some(500.0));
    assert_eq!(rows[0].icms_aliquota.num(), Some(0.12));
    assert_eq!(rows[0].icms_valor.num(), Some(60.0));
    assert_eq!(rows[0].codigo_ncm, "00000000");
    assert_eq!(
        rows[0].inf_nfe_chave,
        "35261011111111000191570010000019991000019991"
    );
}
