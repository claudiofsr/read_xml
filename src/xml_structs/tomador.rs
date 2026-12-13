//! # Código do Tomador do Serviço do CT-e
//! Modelo tipado do papel do tomador (`<toma>`), com resolução quando o XML
//! não o declara e auditoria do art. 340 da Resolução ANTT 5.848/2019.
//! Regras: código explícito nunca é sobrescrito; sem código, exatamente um
//! papel 0..3 com mesmo documento completo → código do papel; `Outros` (4)
//! exige bloco `<toma4>`/`<tomaTerceiro>`/`<toma>` explícito; tomador == emitente
//! sem papel 0..3 é alerta de auditoria.
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CodigoTomador {
    Remetente = 0,
    Expedidor = 1,
    Recebedor = 2,
    Destinatario = 3,
    Outros = 4,
}

impl TryFrom<u8> for CodigoTomador {
    type Error = &'static str;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Remetente),
            1 => Ok(Self::Expedidor),
            2 => Ok(Self::Recebedor),
            3 => Ok(Self::Destinatario),
            4 => Ok(Self::Outros),
            _ => Err("Código de tomador inválido no CT-e (esperado 0..=4)"),
        }
    }
}

impl FromStr for CodigoTomador {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "0" => Ok(Self::Remetente),
            "1" => Ok(Self::Expedidor),
            "2" => Ok(Self::Recebedor),
            "3" => Ok(Self::Destinatario),
            "4" => Ok(Self::Outros),
            _ => Err("Texto inválido para CodigoTomador (esperado \"0\"..=\"4\")"),
        }
    }
}

impl fmt::Display for CodigoTomador {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", *self as u8)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertaAuditoriaTomador {
    TomadorIgualEmitenteInconsistente,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ResultadoTomador {
    pub tomador_codigo: Option<CodigoTomador>,
    pub alerta: Option<AlertaAuditoriaTomador>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocsParticipante<'a> {
    pub cnpj: Option<&'a str>,
    pub cpf: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PapeisTomador<'a> {
    pub emitente: DocsParticipante<'a>,
    pub remetente: DocsParticipante<'a>,
    pub expedidor: DocsParticipante<'a>,
    pub recebedor: DocsParticipante<'a>,
    pub destinatario: DocsParticipante<'a>,
    pub tomador: DocsParticipante<'a>,
}

fn documento_completo(p: DocsParticipante<'_>) -> Option<&str> {
    [p.cnpj, p.cpf]
        .into_iter()
        .flatten()
        .find(|d| !d.is_empty())
}

pub fn resolver_tomador(
    papeis: &PapeisTomador,
    toma4_explicito: bool,
    is_multimodal: bool,
) -> ResultadoTomador {
    let mut resultado = ResultadoTomador::default();
    let Some(doc_tomador) = documento_completo(papeis.tomador) else {
        return resultado;
    };
    let mut achado: Option<CodigoTomador> = None;
    for (codigo, participante) in [
        (CodigoTomador::Remetente, papeis.remetente),
        (CodigoTomador::Expedidor, papeis.expedidor),
        (CodigoTomador::Recebedor, papeis.recebedor),
        (CodigoTomador::Destinatario, papeis.destinatario),
    ] {
        if documento_completo(participante) == Some(doc_tomador) {
            if achado.is_some() {
                return resultado;
            }
            achado = Some(codigo);
        }
    }
    if let Some(codigo) = achado {
        resultado.tomador_codigo = Some(codigo);
        return resultado;
    }
    if !is_multimodal && documento_completo(papeis.emitente) == Some(doc_tomador) {
        resultado.alerta = Some(AlertaAuditoriaTomador::TomadorIgualEmitenteInconsistente);
    }
    if toma4_explicito {
        resultado.tomador_codigo = Some(CodigoTomador::Outros);
    }
    resultado
}

#[cfg(test)]
mod tests {
    use super::*;

    fn papeis<'a>(
        e: Option<&'a str>,
        r: Option<&'a str>,
        x: Option<&'a str>,
        c: Option<&'a str>,
        d: Option<&'a str>,
        t: Option<&'a str>,
    ) -> PapeisTomador<'a> {
        let doc = |v: Option<&'a str>| DocsParticipante { cnpj: v, cpf: None };
        PapeisTomador {
            emitente: doc(e),
            remetente: doc(r),
            expedidor: doc(x),
            recebedor: doc(c),
            destinatario: doc(d),
            tomador: doc(t),
        }
    }

    const EMIT: &str = "11.111.111/0001-11";
    const REM: &str = "22.222.222/0001-22";
    const EXP: &str = "33.333.333/0001-33";
    const REC: &str = "44.444.444/0001-44";
    const DEST: &str = "55.555.555/0001-55";
    const TOM: &str = "66.666.666/0001-66";

    #[test]
    fn tomador_remetente_e_0() {
        let p = papeis(
            Some(EMIT),
            Some(TOM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, false);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Remetente));
        assert!(r.alerta.is_none());
    }

    #[test]
    fn tomador_expedidor_e_1() {
        let p = papeis(
            Some(EMIT),
            Some(REM),
            Some(TOM),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, false);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Expedidor));
        assert!(r.alerta.is_none());
    }

    #[test]
    fn tomador_recebedor_e_2() {
        let p = papeis(
            Some(EMIT),
            Some(REM),
            Some(EXP),
            Some(TOM),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, false);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Recebedor));
        assert!(r.alerta.is_none());
    }

    #[test]
    fn tomador_destinatario_e_3() {
        let p = papeis(
            Some(EMIT),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(TOM),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, false);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Destinatario));
        assert!(r.alerta.is_none());
    }

    #[test]
    fn tomador_ambiguo_nao_classifica() {
        let p = papeis(
            Some(EMIT),
            Some(TOM),
            Some(TOM),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        assert_eq!(
            resolver_tomador(&p, true, false),
            ResultadoTomador::default()
        );
    }

    #[test]
    fn terceiro_sem_toma4_nao_classifica() {
        let p = papeis(
            Some(EMIT),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        assert_eq!(
            resolver_tomador(&p, false, false),
            ResultadoTomador::default()
        );
    }

    #[test]
    fn terceiro_com_toma4_e_4() {
        let p = papeis(
            Some(EMIT),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, false);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Outros));
        assert!(r.alerta.is_none());
    }

    #[test]
    fn emitente_tomador_sem_papel_e_4_com_alerta() {
        let p = papeis(
            Some(TOM),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, false);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Outros));
        assert_eq!(
            r.alerta,
            Some(AlertaAuditoriaTomador::TomadorIgualEmitenteInconsistente)
        );
    }

    #[test]
    fn emitente_tomador_sem_toma4_alerta_sem_codigo() {
        let p = papeis(
            Some(TOM),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, false, false);
        assert_eq!(r.tomador_codigo, None);
        assert!(r.alerta.is_some());
    }

    #[test]
    fn tomador_sem_documento_nada() {
        let p = papeis(
            Some(EMIT),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            None,
        );
        assert_eq!(
            resolver_tomador(&p, true, false),
            ResultadoTomador::default()
        );
    }

    #[test]
    fn tomador_por_cpf() {
        let p = PapeisTomador {
            destinatario: DocsParticipante {
                cnpj: None,
                cpf: Some("123.456.789-00"),
            },
            tomador: DocsParticipante {
                cnpj: None,
                cpf: Some("123.456.789-00"),
            },
            ..Default::default()
        };
        assert_eq!(
            resolver_tomador(&p, true, false).tomador_codigo,
            Some(CodigoTomador::Destinatario)
        );
    }

    #[test]
    fn multimodal_emitente_tomador_sem_alerta() {
        let p = papeis(
            Some(TOM),
            Some(REM),
            Some(EXP),
            Some(REC),
            Some(DEST),
            Some(TOM),
        );
        let r = resolver_tomador(&p, true, true);
        assert_eq!(r.tomador_codigo, Some(CodigoTomador::Outros));
        assert!(r.alerta.is_none());
    }

    #[test]
    fn conversoes() {
        assert_eq!(CodigoTomador::try_from(0), Ok(CodigoTomador::Remetente));
        assert_eq!(CodigoTomador::try_from(4), Ok(CodigoTomador::Outros));
        assert!(CodigoTomador::try_from(5).is_err());
        assert_eq!("0".parse::<CodigoTomador>(), Ok(CodigoTomador::Remetente));
        assert_eq!("4".parse::<CodigoTomador>(), Ok(CodigoTomador::Outros));
        assert!("5".parse::<CodigoTomador>().is_err());
        assert!("Remetente".parse::<CodigoTomador>().is_err());
        assert_eq!(CodigoTomador::Outros.to_string(), "4");
    }
}
