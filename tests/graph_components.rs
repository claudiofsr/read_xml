//! Testes de integracao do grafo DSU compacto (CteComponents) e do grafo de auditoria.
//! Todos os dados, CNPJs e chaves sao estritamente ficticios.

use clap::Parser;
use read_xml::{
    Arguments, CteComponents, ModeloDoc, construir_grafo_cte_audit,
    count_nontrivial_audit_components,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use tempfile::tempdir;

fn chave(i: usize) -> String {
    format!("{i:044}")
}

fn componentes(adj: &HashMap<String, HashSet<String>>) -> CteComponents {
    CteComponents::from_adj(adj.iter().map(|(k, v)| (k, v.iter())))
}

#[test]
fn from_adj_cadeia_longa_forma_uma_componente_linear() {
    const N: usize = 600;
    let chaves: Vec<String> = (0..N).map(chave).collect();
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    for i in 0..N - 1 {
        adj.entry(chaves[i].clone())
            .or_default()
            .insert(chaves[i + 1].clone());
    }

    let comps = componentes(&adj);
    assert_eq!(comps.components.len(), 1, "cadeia deve ser uma componente");
    assert_eq!(comps.components[0].len(), N);
    assert_eq!(comps.cte_to_comp.len(), N);
    assert!(
        comps.components[0].windows(2).all(|w| w[0] < w[1]),
        "membros devem sair ordenados e sem duplicatas"
    );
    assert!(comps.cte_to_comp.values().all(|&id| id == 0));
}

#[test]
fn from_adj_descarta_singletons_e_auto_lacos() {
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    for i in 0..500 {
        adj.insert(chave(i), HashSet::new());
    }
    adj.insert(chave(900), HashSet::from([chave(900)]));
    adj.insert(chave(901), HashSet::from([chave(902)]));

    let comps = componentes(&adj);
    assert_eq!(comps.components.len(), 1);
    assert_eq!(comps.components[0], vec![chave(901), chave(902)]);
    assert_eq!(comps.cte_to_comp.len(), 2);
    assert!(!comps.cte_to_comp.contains_key(&chave(0)));
    assert!(!comps.cte_to_comp.contains_key(&chave(900)));
}

#[test]
fn from_adj_ignora_referencia_com_chave_invalida() {
    let k_57 = "35260111111111000191570010000000011000000011".to_string();
    let chave_invalida = "nao-e-uma-chave-fiscal".to_string();
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    adj.insert(k_57.clone(), HashSet::from([chave_invalida.clone()]));

    let comps = componentes(&adj);
    assert!(comps.components.is_empty());
    assert!(!comps.cte_to_comp.contains_key(&k_57));
    assert!(!comps.cte_to_comp.contains_key(&chave_invalida));
}

#[test]
fn from_adj_nao_mistura_modelos_distintos() {
    let k_57 = "35260111111111000191570010000000011000000011".to_string();
    let k_64 = "35260111111111000191640010000000021000000022".to_string();
    let k_67 = "35260111111111000191670010000000031000000033".to_string();
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    adj.insert(k_57, HashSet::from([k_64.clone(), k_67]));
    let comps = componentes(&adj);
    assert!(comps.components.is_empty());
    assert!(!comps.cte_to_comp.contains_key(&k_64));
}

#[test]
fn from_adj_coincide_com_busca_ingenua() {
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    let mut ligar = |a: usize, b: usize| {
        adj.entry(chave(a)).or_default().insert(chave(b));
    };
    ligar(1, 2);
    ligar(3, 4);
    ligar(4, 5);
    ligar(6, 7);
    ligar(6, 8);
    ligar(8, 9);
    ligar(9, 10);
    ligar(10, 7);
    for i in 12..=18 {
        ligar(11, i);
    }
    adj.insert(chave(99), HashSet::new());

    let mut vizinhos: HashMap<&str, Vec<&str>> = HashMap::new();
    for (de, paras) in &adj {
        for para in paras {
            vizinhos.entry(de.as_str()).or_default().push(para.as_str());
            vizinhos.entry(para.as_str()).or_default().push(de.as_str());
        }
    }
    let comps = componentes(&adj);
    let mut visitados: HashSet<&str> = HashSet::new();
    let mut esperadas: Vec<Vec<String>> = Vec::new();
    for no in vizinhos.keys() {
        if !visitados.insert(no) {
            continue;
        }
        let mut grupo = vec![*no];
        let mut pilha = vec![*no];
        while let Some(atual) = pilha.pop() {
            for &v in vizinhos.get(atual).into_iter().flatten() {
                if visitados.insert(v) {
                    grupo.push(v);
                    pilha.push(v);
                }
            }
        }
        if grupo.len() > 1 {
            let mut g: Vec<String> = grupo.iter().map(|s| s.to_string()).collect();
            g.sort_unstable();
            esperadas.push(g);
        }
    }
    esperadas.sort();
    let mut obtidas = comps.components.clone();
    obtidas.sort();
    assert_eq!(obtidas, esperadas);
    assert!(!comps.cte_to_comp.contains_key(&chave(99)));
}

#[test]
fn from_adj_grupos_heterogeneos_sem_vazamento() {
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    adj.insert(chave(0), HashSet::new());
    let mut ligar = |a: usize, b: usize| {
        adj.entry(chave(a)).or_default().insert(chave(b));
    };
    ligar(1, 2);
    ligar(3, 4);
    ligar(4, 5);
    ligar(6, 7);
    ligar(6, 8);
    ligar(8, 9);
    ligar(9, 10);
    ligar(10, 7);
    for i in 12..=18 {
        ligar(11, i);
    }

    let comps = componentes(&adj);
    assert!(!comps.cte_to_comp.contains_key(&chave(0)));
    assert_eq!(comps.components.len(), 4);
    assert_eq!(comps.cte_to_comp.len(), 2 + 3 + 5 + 8);

    for ids in [
        vec![1usize, 2],
        vec![3, 4, 5],
        vec![6, 7, 8, 9, 10],
        (11..=18).collect::<Vec<_>>(),
    ] {
        let membros: Vec<String> = ids.iter().map(|&i| chave(i)).collect();
        let id = comps.cte_to_comp[&membros[0]];
        assert_eq!(comps.components[id], membros, "componente incompleta");
        for m in &membros {
            assert_eq!(comps.cte_to_comp[m], id, "membro em componente errada");
        }
    }
}

#[test]
fn from_adj_rede_densa_com_ponte_forma_uma_componente() {
    let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
    for (a, b) in [
        (19, 20),
        (20, 21),
        (20, 22),
        (21, 23),
        (22, 23),
        (23, 24),
        (24, 25),
        (25, 26),
        (25, 27),
        (26, 28),
        (27, 29),
        (28, 30),
        (29, 30),
    ] {
        adj.entry(chave(a)).or_default().insert(chave(b));
    }

    let comps = componentes(&adj);
    assert_eq!(comps.components.len(), 1);
    assert_eq!(comps.components[0].len(), 12);
    assert_eq!(comps.cte_to_comp.len(), 12);
    assert!(comps.components[0].windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn construir_grafo_cte_audit_propaga_componentes_e_exclui_cancelados() {
    let dir = tempdir().unwrap();
    let k_nfe_ok = "35260122222222000191550010000000101000000101";
    let k_nfe_canc = "35260122222222000191550010000000111000000112";
    let k_cte_1 = "35260111111111000191570010000000011000000011";
    let k_cte_2 = "35260111111111000191570010000000021000000022";

    let cte1_xml = format!(
        r#"<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte"><CTe><infCte Id="CTe{k_cte_1}" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>1</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi></ide>
<vPrest><vTPrest>100.00</vTPrest><vRec>100.00</vRec></vPrest><imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
<infCTeNorm><infDoc><infNFe><chave>{k_nfe_ok}</chave></infNFe><infNFe><chave>{k_nfe_canc}</chave></infNFe></infDoc></infCTeNorm>
</infCte></CTe><protCTe versao="4.00"><infProt><chCTe>{k_cte_1}</chCTe><cStat>100</cStat></infProt></protCTe></cteProc>"#
    );
    let cte2_xml = format!(
        r#"<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte"><CTe><infCte Id="CTe{k_cte_2}" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>2</nCT><dhEmi>2026-01-10T11:00:00-03:00</dhEmi></ide>
<vPrest><vTPrest>50.00</vTPrest><vRec>50.00</vRec></vPrest><imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
<infCTeNorm><docAnt><emiDocAnt><idDocAnt><idDocAntEle><chCTe>{k_cte_1}</chCTe></idDocAntEle></idDocAnt></emiDocAnt></docAnt></infCTeNorm>
</infCte></CTe><protCTe versao="4.00"><infProt><chCTe>{k_cte_2}</chCTe><cStat>100</cStat></infProt></protCTe></cteProc>"#
    );
    let nfe_canc_xml = format!(
        r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe"><NFe><infNFe Id="NFe{k_nfe_canc}" versao="4.00">
<ide><nNF>11</nNF></ide><det nItem="1"><prod><vProd>10.00</vProd></prod><imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto></det>
<total><ICMSTot><vNF>10.00</vNF></ICMSTot></total><transp><modFrete>0</modFrete></transp>
</infNFe></NFe><protNFe versao="4.00"><infProt><chNFe>{k_nfe_canc}</chNFe><cStat>101</cStat></infProt></protNFe></nfeProc>"#
    );

    let p1 = dir.path().join(format!("{k_cte_1}_CTe.xml"));
    let p2 = dir.path().join(format!("{k_cte_2}_CTe.xml"));
    let p3 = dir.path().join(format!("{k_nfe_canc}_NFe.xml"));
    fs::write(&p1, cte1_xml).unwrap();
    fs::write(&p2, cte2_xml).unwrap();
    fs::write(&p3, nfe_canc_xml).unwrap();

    let nfe_princ = HashSet::from([k_nfe_ok.to_string(), k_nfe_canc.to_string()]);
    let parser_args = Arguments::try_parse_from(["read-xml"]).unwrap();
    let grafo = construir_grafo_cte_audit(&[p1, p2, p3], &nfe_princ, &parser_args);

    assert_eq!(count_nontrivial_audit_components(&grafo), 1);
    let g2 = &grafo[k_cte_2];
    assert!(g2.expected_ctes.contains(k_cte_1));
    assert!(g2.expected_nfes.contains(k_nfe_ok));
    assert!(!g2.expected_nfes.contains(k_nfe_canc));
}

#[test]
fn construir_grafo_cte_audit_estratifica_modelos_55_65_57_64_67() {
    let dir = tempdir().unwrap();
    let k_nfe_55 = "35260122222222000191550010000000151000000151";
    let k_nfce_65 = "35260122222222000191650010000000201000000202";
    let k_cte_57 = "35260111111111000191570010000000051000000055";
    let k_gtve_64 = "35260111111111000191640010000000031000000033";
    let k_cteos_67 = "35260111111111000191670010000000041000000044";

    let cte_57_xml = format!(
        r#"<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte"><CTe><infCte Id="CTe{k_cte_57}" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>1</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi></ide>
<vPrest><vTPrest>100.00</vTPrest><vRec>100.00</vRec></vPrest><imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
<infCTeNorm><infDoc><infNFe><chave>{k_nfe_55}</chave></infNFe><infNFe><chave>{k_nfce_65}</chave></infNFe></infDoc></infCTeNorm>
</infCte></CTe><protCTe versao="4.00"><infProt><chCTe>{k_cte_57}</chCTe><cStat>100</cStat></infProt></protCTe></cteProc>"#
    );
    let cte_os_xml = format!(
        r#"<cteOSProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte"><CTeOS><infCte Id="CTe{k_cteos_67}" versao="4.00">
<ide><CFOP>5357</CFOP><nCT>4</nCT><dhEmi>2026-01-10T12:00:00-03:00</dhEmi></ide>
<vPrest><vTPrest>200.00</vTPrest><vRec>200.00</vRec></vPrest><imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
<infCTeNorm><infGTVe><chCTe>{k_gtve_64}</chCTe></infGTVe></infCTeNorm>
</infCte></CTeOS><protCTe versao="4.00"><infProt><chCTe>{k_cteos_67}</chCTe><cStat>100</cStat></infProt></protCTe></cteOSProc>"#
    );
    let gtve_xml = format!(
        r#"<GTVeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte"><GTVe><infCte Id="CTe{k_gtve_64}" versao="4.00">
<ide><CFOP>5353</CFOP><nCT>3</nCT><dhEmi>2026-01-10T11:00:00-03:00</dhEmi></ide>
<detGTV><infEspecie><tpEspecie>1</tpEspecie><vEspecie>300.00</vEspecie></infEspecie></detGTV>
</infCte></GTVe><protCTe versao="4.00"><infProt><chCTe>{k_gtve_64}</chCTe><cStat>100</cStat></infProt></protCTe></GTVeProc>"#
    );

    let p1 = dir.path().join(format!("{k_cte_57}_CTe.xml"));
    let p2 = dir.path().join(format!("{k_cteos_67}_CTe.xml"));
    let p3 = dir.path().join(format!("{k_gtve_64}_CTe.xml"));
    fs::write(&p1, cte_57_xml).unwrap();
    fs::write(&p2, cte_os_xml).unwrap();
    fs::write(&p3, gtve_xml).unwrap();

    let nfe_princ = HashSet::from([k_nfe_55.to_string(), k_nfce_65.to_string()]);
    let parser_args = Arguments::try_parse_from(["read-xml"]).unwrap();
    let grafo = construir_grafo_cte_audit(&[p1, p2, p3], &nfe_princ, &parser_args);

    let g57 = &grafo[k_cte_57];
    assert!(g57.expected_nfes.contains(k_nfe_55));
    assert!(!g57.expected_nfes.contains(k_nfce_65));
    assert!(g57.expected_nfces_65.contains(k_nfce_65));

    let g67 = &grafo[k_cteos_67];
    assert!(!g67.expected_ctes.contains(k_gtve_64));
    assert!(g67.expected_gtves_64.contains(k_gtve_64));
    assert!(g57.referencias_por_modelo[&ModeloDoc::Nfe55].contains(k_nfe_55));
    assert!(g57.referencias_por_modelo[&ModeloDoc::Nfce65].contains(k_nfce_65));
}

#[test]
fn referencias_estratificadas_capturam_modelos_58_62_66_99_01_07_22() {
    let k_cte = "35260111111111000191570010000000081000000088";
    let k_mdfe_58 = "35260111111111000191580010000000111000000111";
    let k_nfcom_62 = "35260111111111000191620010000000121000000122";
    let k_nf3e_66 = "35260111111111000191660010000000131000000133";
    let k_dce_99 = "35260111111111000191990010000000141000000144";

    let cte_xml = format!(
        r#"<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte"><CTe><infCte Id="CTe{k_cte}" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>8</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi></ide>
<vPrest><vTPrest>100.00</vTPrest><vRec>100.00</vRec></vPrest><imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
<infCTeNorm>
  <infDoc>
    <infNF><mod>01</mod><serie>1</serie><nDoc>1001</nDoc></infNF>
    <infOutros><tpDoc>22</tpDoc><nDoc>9002</nDoc></infOutros>
  </infDoc>
  <docAnt><emiDocAnt><idDocAnt><idDocAntPap><tpDoc>07</tpDoc><serie>2</serie><nDoc>7003</nDoc></idDocAntPap></idDocAnt></emiDocAnt></docAnt>
</infCTeNorm>
</infCte></CTe><protCTe versao="4.00"><infProt><chCTe>{k_cte}</chCTe><cStat>100</cStat></infProt></protCTe></cteProc>"#
    );
    let proc_cte: read_xml::cte::CteProc = quick_xml::de::from_str(&cte_xml).unwrap();
    let info_cte = proc_cte.get_info();
    assert!(info_cte.referencias_por_modelo[&ModeloDoc::NotaFiscal01].contains("1/1001"));
    assert!(info_cte.referencias_por_modelo[&ModeloDoc::ServicoTransporte07].contains("2/7003"));
    assert!(info_cte.referencias_por_modelo[&ModeloDoc::Telecomunicacao22].contains("9002"));

    let k_nfe = "35260111111111000191550010000000091000000099";
    let nfe_xml = format!(
        r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe"><NFe><infNFe Id="NFe{k_nfe}" versao="4.00">
<ide><nNF>9</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF>
  <gCompraGov><refDFeAnt>{k_mdfe_58}</refDFeAnt><refDFeAnt>{k_nfcom_62}</refDFeAnt></gCompraGov>
</ide>
<det nItem="1"><prod><xProd>ITEM</xProd><NCM>84713019</NCM><CFOP>5102</CFOP><vProd>10.00</vProd></prod>
<imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto>
<DFeReferenciado><chaveAcesso>{k_nf3e_66}</chaveAcesso></DFeReferenciado></det>
<total><ICMSTot><vProd>10.00</vProd><vNF>10.00</vNF></ICMSTot></total><transp><modFrete>0</modFrete></transp>
<DFeReferenciado><chaveAcesso>{k_dce_99}</chaveAcesso></DFeReferenciado>
</infNFe></NFe><protNFe versao="4.00"><infProt><chNFe>{k_nfe}</chNFe><cStat>100</cStat></infProt></protNFe></nfeProc>"#
    );
    let proc_nfe: read_xml::nfe::NfeProc = quick_xml::de::from_str(&nfe_xml).unwrap();
    let info_nfe = &proc_nfe.get_infos()[0];
    assert!(info_nfe.referencias_por_modelo[&ModeloDoc::Mdfe58].contains(k_mdfe_58));
    assert!(info_nfe.referencias_por_modelo[&ModeloDoc::Nfcom62].contains(k_nfcom_62));
    assert!(info_nfe.referencias_por_modelo[&ModeloDoc::Nf3e66].contains(k_nf3e_66));
    assert!(info_nfe.referencias_por_modelo[&ModeloDoc::Dce99].contains(k_dce_99));
}
