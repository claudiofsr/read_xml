//! # Ajuste automatico de largura de colunas (auto_fit) reutilizavel.
//!
//! Modulo independente de dominio: mede a largura real de exibicao no Excel via
//! metricas do `rust_xlsxwriter`, percorrendo os campos com `serde_json` e
//! combinando maximos em paralelo com Rayon. Pode ser copiado/compartilhado entre
//! projetos pois depende apenas de `serde`, `serde_json`, `rayon` e `rust_xlsxwriter`.
use rayon::prelude::*;
use rust_xlsxwriter::{Worksheet, XlsxError, cell_autofit_width};
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;

/// Limite de colunas do Excel.
const COLUNAS_MAX_EXCEL: usize = 16_384;
/// Margem (bordas + botao de filtro) somada a largura util.
const MARGEM: f64 = 4.0;
/// Largura mínima e máxima de coluna, em unidades do Excel (largura do dígito "0" da fonte padrão).
pub const WIDTH_MIN: f64 = 10.0;
pub const WIDTH_MAX: f64 = 160.0;
/// Linhas em que o cabecalho pode quebrar.
const LINHAS_DO_CABECALHO: f64 = 4.0;
/// Tamanho da fonte padrão do Excel (Calibri 11): referência da unidade de largura.
const FONTE_PADRAO: f64 = 11.0;
/// Largura real do digito `0` na Calibri 11 (pixels).
const PIXELS_DO_DIGITO_PADRAO: f64 = 6.70;

/// Formato visual da coluna, para fins de largura de exibicao.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnFormat {
    /// Texto/centralizado: largura do texto serializado.
    Text,
    /// Numero com mascara `#,##0.00` / `#,##0.0000`.
    Number { casas: u32, milhar: bool },
    /// Data `dd/mm/aaaa`: largura fixa derivada do texto.
    Date,
}

impl ColumnFormat {
    /// Mascara monetaria de 2 casas com separador de milhar.
    pub const fn moeda() -> Self {
        Self::Number {
            casas: 2,
            milhar: true,
        }
    }
    /// Mascara de aliquota de 4 casas com separador de milhar.
    pub const fn aliquota() -> Self {
        Self::Number {
            casas: 4,
            milhar: true,
        }
    }
    const fn formato_numerico(self) -> Option<(u32, bool)> {
        match self {
            Self::Number { casas, milhar } => Some((casas, milhar)),
            _ => None,
        }
    }
}

#[inline]
fn escala_da_fonte(tamanho: f64) -> f64 {
    (PIXELS_DO_DIGITO_PADRAO * tamanho / FONTE_PADRAO).round() / PIXELS_DO_DIGITO_PADRAO
}

#[inline]
fn teto_largura_dados(font_data: f64) -> f64 {
    (WIDTH_MAX - MARGEM) / escala_da_fonte(font_data) + 1.0
}

static PIXELS_POR_DIGITO_CALIBRI_11: LazyLock<f64> = LazyLock::new(|| {
    f64::from(cell_autofit_width("0").saturating_sub(cell_autofit_width(""))).max(1.0)
});

static LARGURAS_ASCII: LazyLock<[f64; 128]> = LazyLock::new(|| {
    let padding = cell_autofit_width("");
    std::array::from_fn(|i| {
        let c = char::from(i as u8);
        f64::from(cell_autofit_width(&c.to_string()).saturating_sub(padding))
            / *PIXELS_POR_DIGITO_CALIBRI_11
    })
});

static LARGURA_UNICODE: LazyLock<f64> = LazyLock::new(|| {
    f64::from(cell_autofit_width("é").saturating_sub(cell_autofit_width("")))
        / *PIXELS_POR_DIGITO_CALIBRI_11
});

#[inline]
fn largura_caractere(c: char) -> f64 {
    if c.is_ascii() {
        LARGURAS_ASCII[c as usize]
    } else {
        *LARGURA_UNICODE
    }
}

fn largura_texto(texto: &str) -> f64 {
    texto
        .lines()
        .map(|l| l.chars().map(largura_caractere).sum::<f64>())
        .fold(0.0, f64::max)
}

#[inline]
fn largura_data() -> f64 {
    largura_texto("00/00/0000")
}

#[inline]
fn digitos_inteiros(valor: f64) -> usize {
    let inteiro = valor.abs().trunc();
    if !inteiro.is_finite() || inteiro < 1.0 {
        return 1;
    }
    let mut digitos = inteiro.log10().floor() as usize + 1;
    if inteiro < 10_f64.powi((digitos - 1) as i32) {
        digitos -= 1;
    } else if digitos < 309 && inteiro >= 10_f64.powi(digitos as i32) {
        digitos += 1;
    }
    digitos
}

fn largura_numero(valor: f64, fmt: ColumnFormat) -> f64 {
    if !valor.is_finite() {
        return largura_texto(&valor.to_string());
    }
    let Some((casas, milhar)) = fmt.formato_numerico() else {
        return largura_texto(&valor.to_string());
    };
    let meio_ulp = 0.5 / 10_f64.powi(casas as i32);
    let digitos = digitos_inteiros(valor.abs() + meio_ulp);
    let w_d = largura_caractere('0');
    let w_s = largura_caractere(',');
    let sep = if milhar { (digitos - 1) / 3 } else { 0 };
    let sinal = if valor < 0.0 {
        largura_caractere('-')
    } else {
        0.0
    };
    sinal + digitos as f64 * w_d + (sep + 1) as f64 * w_s + casas as f64 * w_d
}

fn largura_inteiro(valor: i128, fmt: ColumnFormat) -> f64 {
    if fmt.formato_numerico().is_some() {
        return largura_numero(valor as f64, fmt);
    }
    let abs = valor.unsigned_abs();
    let digitos = if abs == 0 {
        1
    } else {
        abs.ilog10() as usize + 1
    };
    let sinal = if valor < 0 {
        largura_caractere('-')
    } else {
        0.0
    };
    sinal + digitos as f64 * largura_caractere('0')
}

fn largura_da_coluna(dados: f64, nome: &str, font_data: f64, font_header: f64) -> f64 {
    let palavra = nome
        .split_whitespace()
        .map(largura_texto)
        .fold(0.0, f64::max);
    let linha = largura_texto(nome) / LINHAS_DO_CABECALHO;
    let cabecalho = palavra.max(linha) * escala_da_fonte(font_header);
    ((dados * escala_da_fonte(font_data)).max(cabecalho) + MARGEM)
        .ceil()
        .clamp(WIDTH_MIN, WIDTH_MAX)
}

#[inline]
fn validar_num_colunas(n: usize) -> Result<u16, XlsxError> {
    if n > COLUNAS_MAX_EXCEL {
        return Err(XlsxError::ParameterError(format!(
            "auto_fit: {n} colunas excedem o limite de {COLUNAS_MAX_EXCEL} do Excel"
        )));
    }
    Ok(n as u16)
}

fn largura_valor(valor: &Value, fmt: ColumnFormat) -> Option<f64> {
    let l = match valor {
        Value::Null => 0.0,
        Value::Bool(v) => largura_texto(if *v { "TRUE" } else { "FALSE" }),
        Value::String(_) if fmt == ColumnFormat::Date => largura_data(),
        Value::String(t) => largura_texto(t),
        Value::Number(_) if fmt == ColumnFormat::Date => largura_data(),
        Value::Number(n) => {
            if let Some(v) = n.as_i64() {
                largura_inteiro(i128::from(v), fmt)
            } else if let Some(v) = n.as_u64() {
                largura_inteiro(i128::from(v), fmt)
            } else {
                largura_numero(n.as_f64()?, fmt)
            }
        }
        Value::Array(_) | Value::Object(_) => return None,
    };
    (l.is_finite() && l >= 0.0).then_some(l)
}

fn medir_linha(
    valor: &Value,
    headers: &[&str],
    formats: &[ColumnFormat],
    maximos: &mut [f64],
    teto: f64,
) -> Option<()> {
    let campos = valor.as_object()?;
    if campos.len() != headers.len() || maximos.len() != headers.len() {
        return None;
    }
    for (i, &nome) in headers.iter().enumerate() {
        let campo = campos.get(nome)?;
        if maximos[i] >= teto {
            continue;
        }
        maximos[i] = maximos[i].max(largura_valor(campo, formats[i])?);
    }
    Some(())
}

/// Mede todas as linhas em paralelo e devolve a largura final de cada coluna.
pub fn medir_larguras<T>(
    lines: &[T],
    headers: &[&str],
    formats: &[ColumnFormat],
    font_data: f64,
    font_header: f64,
) -> Result<Vec<f64>, XlsxError>
where
    T: Serialize + Sync,
{
    let n = usize::from(validar_num_colunas(headers.len())?);
    if formats.len() != n {
        return Err(XlsxError::ParameterError(
            "auto_fit: cada coluna deve ter exatamente um formato, na mesma ordem".into(),
        ));
    }
    let teto = teto_largura_dados(font_data);
    let maximos = lines
        .par_iter()
        .enumerate()
        .try_fold(
            || vec![0.0_f64; n],
            |mut m, (i, line)| -> Result<Vec<f64>, usize> {
                let v = serde_json::to_value(line).map_err(|_| i + 1)?;
                medir_linha(&v, headers, formats, &mut m, teto).ok_or(i + 1)?;
                Ok(m)
            },
        )
        .try_reduce(
            || vec![0.0_f64; n],
            |mut a, b| {
                for (x, y) in a.iter_mut().zip(b) {
                    *x = x.max(y);
                }
                Ok(a)
            },
        )
        .map_err(|linha| {
            XlsxError::ParameterError(format!(
                "auto_fit: falha ao medir a linha {linha}; estrutura Serde divergente dos cabecalhos ou tipo nao suportado"
            ))
        })?;
    Ok(headers
        .iter()
        .zip(maximos)
        .map(|(nome, d)| largura_da_coluna(d, nome, font_data, font_header))
        .collect())
}

/// Ajusta as larguras das colunas da planilha ao conteudo exibido.
///
/// `font_data`/`font_header` sao os tamanhos de fonte usados nas celulas de dados
/// e de cabecalho, respectivamente (ex.: 14.0 e 12.0).
pub fn auto_fit<T>(
    worksheet: &mut Worksheet,
    lines: &[T],
    headers: &[&str],
    formats: &[ColumnFormat],
    font_data: f64,
    font_header: f64,
) -> Result<(), XlsxError>
where
    T: Serialize + Sync,
{
    for (i, w) in medir_larguras(lines, headers, formats, font_data, font_header)?
        .into_iter()
        .enumerate()
    {
        // medir_larguras ja validou o limite de 16.384 colunas (< u16::MAX).
        worksheet.set_column_width(i as u16, w)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests_auto_fit {
    use super::*;
    use serde::Serialize;

    #[derive(Default, Serialize)]
    struct Linha {
        #[serde(rename = "chave")]
        chave: Option<String>,
        #[serde(rename = "valor")]
        valor: Option<f64>,
        #[serde(rename = "aliq")]
        aliq: Option<f64>,
        #[serde(rename = "data")]
        data: Option<String>,
        #[serde(rename = "texto")]
        texto: Option<String>,
    }

    fn headers() -> &'static [&'static str] {
        &["chave", "valor", "aliq", "data", "texto"]
    }
    fn formats() -> Vec<ColumnFormat> {
        vec![
            ColumnFormat::Text,
            ColumnFormat::moeda(),
            ColumnFormat::aliquota(),
            ColumnFormat::Date,
            ColumnFormat::Text,
        ]
    }

    #[test]
    fn digitos_inteiros_limites() {
        assert_eq!(digitos_inteiros(0.0), 1);
        assert_eq!(digitos_inteiros(9.999), 1);
        assert_eq!(digitos_inteiros(10.0), 2);
        assert_eq!(digitos_inteiros(999.999 + 0.005), 4);
        assert_eq!(digitos_inteiros(1e308), 309);
        assert_eq!(digitos_inteiros(f64::NAN), 1);
    }

    #[test]
    fn escala_fonte_pixels_inteiros() {
        assert!((escala_da_fonte(11.0) - 7.0 / PIXELS_DO_DIGITO_PADRAO).abs() < 1e-12);
        assert!((escala_da_fonte(14.0) - 9.0 / PIXELS_DO_DIGITO_PADRAO).abs() < 1e-12);
        assert!((escala_da_fonte(12.0) - 7.0 / PIXELS_DO_DIGITO_PADRAO).abs() < 1e-12);
    }

    #[test]
    fn largura_numero_bate_com_texto_formatado() {
        for (v, f, ex) in [
            (0.0, ColumnFormat::moeda(), "0,00"),
            (1234.56, ColumnFormat::moeda(), "1,234,56"),
            (-1234.56, ColumnFormat::moeda(), "-1,234,56"),
            (0.65, ColumnFormat::aliquota(), "0,6500"),
        ] {
            assert!((largura_numero(v, f) - largura_texto(ex)).abs() < 1e-9);
        }
    }

    #[test]
    fn medir_preserva_precisao_e_clampa() {
        let row = Linha {
            chave: Some("35260111111111000191550010000000101000000101".into()),
            valor: Some(1234.56),
            aliq: Some(0.18),
            data: Some("31/01/2026".into()),
            texto: Some("X".repeat(400)),
        };
        let w = medir_larguras(&[row], headers(), &formats(), 14.0, 12.0).unwrap();
        assert_eq!(w.len(), 5);
        for x in &w {
            assert!(x.is_finite() && *x >= WIDTH_MIN && *x <= WIDTH_MAX);
        }
        assert_eq!(w[4], WIDTH_MAX, "texto gigante deve saturar");
        assert!(
            medir_larguras(&[Linha::default()], headers(), &formats()[..4], 14.0, 12.0).is_err()
        );
    }

    #[test]
    fn data_textual_e_nativa_tem_mesma_largura() {
        let a = Linha {
            data: Some("31/01/2026".into()),
            ..Default::default()
        };
        let w = medir_larguras(&[a], headers(), &formats(), 14.0, 12.0).unwrap();
        assert!((w[3] - largura_da_coluna(largura_data(), "data", 14.0, 12.0)).abs() < 1e-9);
    }
}

/// Blindagem reposta apos a extracao do modulo (Mandamento 09):
/// medicao de texto multilinha, falha explicita em tipo nao escalar,
/// divergencia de cabecalhos e saturacao sem perda do maximo.
#[cfg(test)]
mod tests_auto_fit_extremos {
    use super::*;
    use serde::Serialize;

    #[derive(Default, Serialize)]
    struct LinhaTexto {
        #[serde(rename = "texto")]
        texto: Option<String>,
    }

    #[test]
    fn largura_texto_usa_maior_linha_e_data_derivada_do_texto() {
        assert!(
            (largura_texto("AB\nCDE") - largura_texto("CDE")).abs() < 1e-9,
            "deve medir a maior linha visivel"
        );
        assert!((largura_data() - largura_texto("00/00/0000")).abs() < 1e-9);
        assert!(largura_data() > 0.0);
        assert_eq!(largura_texto(""), 0.0);
    }

    #[test]
    fn campo_nao_escalar_falha_explicitamente() {
        assert!(largura_valor(&Value::Array(vec![Value::Null]), ColumnFormat::Text).is_none());
        assert!(
            largura_valor(&Value::Object(serde_json::Map::new()), ColumnFormat::Text).is_none()
        );
    }

    #[test]
    fn cabecalho_divergente_da_struct_falha() {
        let headers = ["inexistente"];
        let formats = [ColumnFormat::Text];
        let mut maximos = [0.0];
        let valor = serde_json::to_value(LinhaTexto::default()).unwrap();
        assert!(medir_linha(&valor, &headers, &formats, &mut maximos, f64::INFINITY).is_none());
        assert_eq!(maximos[0], 0.0, "falha nao pode alterar o maximo");
    }

    #[test]
    fn saturacao_dispensa_medicao_sem_perder_o_maximo() {
        let headers = ["texto"];
        let formats = [ColumnFormat::Text];
        let mut maximos = [50.0];
        let linha = LinhaTexto {
            texto: Some("X".repeat(400)),
        };
        let valor = serde_json::to_value(&linha).unwrap();
        assert!(medir_linha(&valor, &headers, &formats, &mut maximos, 10.0).is_some());
        assert_eq!(maximos[0], 50.0, "coluna saturada nao deve ser remedida");
    }
}
