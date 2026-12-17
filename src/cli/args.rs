use clap::{
    ArgAction, CommandFactory, Parser, Subcommand,
    builder::{
        Styles,
        styling::{AnsiColor, Effects},
    },
};
use clap_complete::{Generator, Shell, generate};
use claudiofsr_lib::clear_terminal_screen;
use std::{io, path::PathBuf};

use crate::{ExcelMemoryMode, XmlParserResult, parse_xml_and_print_struct, print_nodes};

/// Custom Clap styling to mimic a beautiful colored help menu.
fn get_styles() -> Styles {
    let cyan = AnsiColor::Cyan.on_default();
    let green = AnsiColor::Green.on_default();
    let yellow = AnsiColor::Yellow.on_default();

    Styles::styled()
        .header(yellow | Effects::BOLD)
        .usage(yellow | Effects::BOLD)
        .literal(green)
        .placeholder(cyan)
}

// https://docs.rs/clap/latest/clap/struct.Command.html#method.help_template
const APPLET_TEMPLATE: &str = "\
{before-help}
{about-with-newline}
{usage-heading} {usage}

{all-args}
{after-help}";

#[derive(Parser, Debug)]
#[command(
    // Read from `Cargo.toml`
    author, version, about,
    long_about = None,
    next_line_help = true,
    help_template = APPLET_TEMPLATE,
    styles=get_styles(),
)]
pub struct Arguments {
    /// Retain at most N fiscal documents per type during XML extraction (streaming sampling)
    #[arg(long("amostragem"), required = false)]
    pub amostragem: Option<usize>,

    /// Retain X fiscal documents with the highest values when --amostragem is enabled
    #[arg(
        long("maiores"),
        alias("amostra-maiores"),
        requires = "amostragem",
        required = false
    )]
    pub amostra_maiores: Option<usize>,

    /// Retain Y random fiscal documents uniformly when --amostragem is enabled
    #[arg(
        long("random"),
        alias("amostra-aleatoria"),
        requires = "amostragem",
        required = false
    )]
    pub amostra_aleatoria: Option<usize>,

    /// Optional deterministic seed for reproducible random sampling (--amostragem)
    #[arg(long("seed"), requires = "amostragem", required = false)]
    pub sample_seed: Option<u64>,

    /// Avoid creating XLSX files after parsing XML files
    #[arg(short, long, default_value_t = false, action = ArgAction::SetTrue)]
    pub avoid: bool,

    /// Out-of-core execution on disk for large/giant batches (50 GB+ ZIPs, millions of XMLs)
    ///
    /// Uses 64 compressed shards (postcard + zstd) in the current directory and K-way
    /// external merge sort, keeping peak RAM bounded and forcing Excel constant-memory mode.
    #[arg(short('b'), long("buffer"), default_value_t = false)]
    pub buffer: bool,

    /// Collapse two or more consecutive spaces into a single space
    #[arg(long("collapse-spaces"), default_value_t = false)]
    pub collapse_spaces: bool,

    /// Write CSV (Comma Separated Values) files
    #[arg(
        short,
        long,
        value_parser,
        verbatim_doc_comment,
        default_value_t = false
    )]
    pub csv: bool,

    /// Set the field delimiter to use when writing CSV (default: ';')
    #[arg(
        short('d'),
        long,
        env("DELIMITER_CSV"),
        requires = "csv",
        required = false,
        default_value_t = ';'
    )]
    pub delimiter: char,

    /// Match original Receita Federal CSVs strictly: *DIVERSOS* on CTe rows with 2+ linked NFes (-r)
    #[arg(long("diversos"), requires = "receita", default_value_t = false)]
    pub diversos: bool,

    /// Display fiscal document keys (CTe and NFe) not found
    ///
    /// With --filtro, lists the requested keys not found in the batch instead:
    /// pure 44-character keys, one per line on stdout (no headers), ready to be
    /// redirected to a file and reused as another --filtro input.
    ///
    /// Examples:
    ///
    /// read-xml -tae > output_missing_docs
    ///
    /// read-xml -catr -f chaves_extraidas.txt -e > chaves_nao_encontradas.txt
    #[arg(short, long, default_value_t = false)]
    pub exibir_chaves_nao_encontradas: bool,

    /// Display correlated fiscal document keys (CTe and NFe)
    ///
    /// Examples:
    ///
    /// read-xml -ta --exibir-correlacoes > output_correlated_docs
    ///
    /// read-xml -taei 100 --exibir-correlacoes > output_missing_and_correlated_docs
    #[arg(long, default_value_t = false)]
    pub exibir_correlacoes: bool,

    /// Filter fiscal documents by 44-character access keys (numeric or alphanumeric) listed in a text file
    ///
    /// One key per line; blank lines and `#` comments are ignored.
    /// NF-e items are kept when their key is listed; CT-e documents are kept when
    /// their own key or any referenced NF-e key is listed; events/cancellations are
    /// kept when the affected document key is listed. e-Financeira is discarded
    /// while filtering (no 44-character access key).
    ///
    /// Example:
    ///
    /// read-xml -catr -f chaves_extraidas.txt
    #[arg(
        short('f'),
        long("filtro"),
        visible_alias("chaves"),
        required = false,
        conflicts_with = "check"
    )]
    pub filtro: Option<PathBuf>,

    /**
    If provided, outputs the completion file for given shell.

    ### How to generate shell completions for Z-shell:

    #### Example (as root):

    Generate completions to read-xml.

    Visible to all system users.

    ```console

        mkdir -p /usr/local/share/zsh/site-functions

        read-xml --generate=zsh > /usr/local/share/zsh/site-functions/_read_xml

        compinit && zsh

    ```

    See `rustup completions` for detailed help.

    <https://github.com/clap-rs/clap/blob/master/clap_complete/examples/completion-derive.rs>
    */
    #[arg(short('g'), long("generate"), value_enum)]
    pub generator: Option<Shell>,

    /// Set maximum number of items with NCM information to be collected
    ///
    /// Items are collected in descending order of value
    #[arg(short('i'), long("itens"), required = false, default_value_t = 100)]
    pub itens: usize,

    /// Set the maximum number of lines in the output files with the found keys
    ///
    /// Each file will contain at most N 44-digit fiscal document keys
    /// (generated as nfes-00001.txt, ctes-00001.txt, etc.)
    #[arg(
        short,
        long,
        required = false,
        value_parser = clap::value_parser!(u64).range(900..)
    )]
    pub linhas: Option<u64>,

    /// Keep literal escape sequences (`\n`, `\r`, `\t`) intact instead of replacing them with spaces
    #[arg(short('k'), long("keep-escapes"), default_value_t = false)]
    pub keep_escapes: bool,

    /// Set maximum depth to recursively search XML files
    ///
    /// Avoid descending into directories when the depth is exceeded
    #[arg(short('m'), long("max_depth"), required = false)]
    pub max_depth: Option<usize>,

    /// Set the memory consumption mode when writing Excel files
    ///
    /// Available options: constant, low, memory
    #[arg(
        long = "memory-mode",
        value_enum,
        required = false,
        default_value_t = ExcelMemoryMode::default()
    )]
    pub memory_mode: ExcelMemoryMode,

    /// Print nodes from XML files
    #[arg(short('n'), long("nodes"), required = false)]
    pub nodes: Option<PathBuf>,

    /// Set a .zip/.xml file or a directory path, otherwise recursively search
    /// for .zip and .xml files in the current directory
    #[arg(short('p'), long("path"), required = false)]
    pub path: Option<PathBuf>,

    /// Transform CTe and NFe output to the Receita Federal standard layout (56 columns)
    ///
    /// Numeric columns are emitted as native types: integers (CRT, note/item number,
    /// CFOP, DI), floats (tax bases, rates, amounts) and dates (DD/MM/YYYY in CSV,
    /// real Excel dates in XLSX). NCM stays textual to preserve leading zeros.
    /// Absent/blank XML values remain empty cells (never `<N/D>` or `0.0`); explicit `0.00` is preserved.
    ///
    /// Examples:
    ///
    /// read-xml -catr
    ///
    /// read-xml -catrb --collapse-spaces
    #[arg(short('r'), long("receita"), default_value_t = false)]
    pub receita: bool,

    /// Parse CTe or NFe XML file and print Rust struct
    ///
    /// Save this result as a file.rs and use it to (de)serialize an XML document with serde
    ///
    /// read-xml -s cte.xml > file.rs
    #[arg(short('s'), long("structure"), required = false)]
    pub structure: Option<PathBuf>,

    /// Show total execution time
    #[arg(short('t'), long("time"), default_value_t = false)]
    pub time: bool,

    /// Verify XML tag consistency in .zip files and loose .xml files (without generating spreadsheets)
    #[arg(short('C'), long("check"), default_value_t = false)]
    pub check: bool,

    /// Wipe (Clear) the terminal screen before processing XML files
    #[arg(short('w'), long("wipe_terminal"), default_value_t = false)]
    pub wipe_terminal: bool,

    /// Verify check digits (DV) of 44-char access keys (use --dv-chaves=false to disable)
    #[arg(
        long = "dv-chaves",
        default_value_t = true,
        default_missing_value = "true",
        num_args = 0..=1,
        require_equals = true,
        action = ArgAction::Set,
        global = true
    )]
    pub dv_chaves: bool,

    /// Verify check digits (DV) of CNPJs (use --dv-cnpjs=false to disable)
    #[arg(
        long = "dv-cnpjs",
        default_value_t = true,
        default_missing_value = "true",
        num_args = 0..=1,
        require_equals = true,
        action = ArgAction::Set,
        global = true
    )]
    pub dv_cnpjs: bool,

    /// Verify check digits (DV) of CPFs (use --dv-cpfs=false to disable)
    #[arg(
        long = "dv-cpfs",
        default_value_t = true,
        default_missing_value = "true",
        num_args = 0..=1,
        require_equals = true,
        action = ArgAction::Set,
        global = true
    )]
    pub dv_cpfs: bool,

    /// Disable all check digit (DV) verifications (keys, CNPJs and CPFs)
    #[arg(long = "sem-dv", default_value_t = false, global = true)]
    pub sem_dv: bool,

    /// Show typical and complete usage examples
    #[arg(short('X'), long("exemplos"), default_value_t = false, global = true)]
    pub exemplos: bool,

    /// Show intermediate runtime messages
    #[arg(short('v'), long("verbose"), default_value_t = false)]
    pub verbose: bool,

    /// Comandos especializados (mantém a CLI legada quando omitido).
    #[command(subcommand)]
    pub command: Option<RootCommand>,
}

impl Arguments {
    /// Constrói `Arguments`; retorna `Ok(None)` quando uma ação de consulta rápida
    /// (`--generate`, `--structure`, `--nodes`) já foi executada com sucesso.
    pub fn build() -> XmlParserResult<Option<Arguments>> {
        let args: Arguments = Arguments::parse();
        if args.exemplos {
            match &args.command {
                Some(RootCommand::Audit(_)) => print_audit_examples(),
                None => print_examples(),
            }
            return Ok(None);
        }

        if args.csv && !args.delimiter.is_ascii() {
            return Err(crate::XmlParserError::InvalidDocument(format!(
                "delimitador CSV invalido '{}': o formato CSV aceita apenas 1 byte ASCII",
                args.delimiter
            )));
        }

        if let Some(generator) = args.generator {
            args.print_completions(generator);
            return Ok(None);
        }

        if args.wipe_terminal {
            clear_terminal_screen();
        }

        if let Some(xml_path) = &args.structure {
            parse_xml_and_print_struct(xml_path)?;
            return Ok(None);
        }

        if let Some(xml_path) = &args.nodes {
            print_nodes(xml_path)?;
            return Ok(None);
        }

        Ok(Some(args))
    }

    /// Print shell completions to standard output
    fn print_completions<G>(&self, gnt: G)
    where
        G: Generator + std::fmt::Debug,
    {
        let mut cmd = Arguments::command();
        let cmd_name = cmd.get_name().to_string();
        let mut stdout = io::stdout();

        eprintln!("Generating completion file for {gnt:?}...");
        generate(gnt, &mut cmd, cmd_name, &mut stdout);
    }
}

const GENERAL_EXAMPLES: &str = "\
EXEMPLOS TIPICOS E COMPLETOS DE USO (dados ficticios)

1) Extracao padrao no layout da Receita Federal (56 colunas):
   # Em memoria (maxima velocidade para lotes pequenos/medios; -a evita XLSX):
   read-xml -catr --collapse-spaces

   # Out-of-core em disco (-b: ideal para .zips de 50+ GB e milhoes de XMLs):
   read-xml -catrb --collapse-spaces

   # Gerando CSV e XLSX em constant-memory a partir de um diretorio/ZIP especifico:
   read-xml -cr --memory-mode constant -p pasta_xmls/

2) Amostragem estratificada em streaming (--amostragem):
   # Retem ate 100 docs/tipo (30 maiores em valor + 70 aleatorios com seed fixa):
   read-xml -catr --amostragem 100 --maiores 30 --seed 1973

   # Retem 50 documentos puramente aleatorios por tipo:
   read-xml -catr --amostragem 50 --random 50 --seed 42

3) Filtro por chaves de 44 caracteres (-f / --filtro) e chaves ausentes (-e):
   # Extrai apenas documentos relacionados as chaves listadas (numericas ou alfanumericas):
   read-xml -catrb -f chaves.txt

   # Salva chaves nao encontradas em stdout (1 por linha, reutilizavel em novo -f):
   read-xml -catrb -f chaves.txt -e > chaves_nao_encontradas.txt

   # Sem -f: exibe chaves referenciadas por CT-es que faltam no lote:
   read-xml -tae > ausentes_referenciadas.txt

4) Particionamento de chaves (-l), correlacoes e delimitador CSV (-d):
   # Gera nfes-00001.txt, ctes-00001.txt com ate 999 chaves por arquivo (ReceitaNet-BX):
   read-xml -catrb -l 999

   # Exibe mapa completo de correlacoes CT-e <-> NF-e, NCMs e Tomadores:
   read-xml -ta --exibir-correlacoes

   # Altera delimitador CSV para virgula (ou via variavel DELIMITER_CSV=','):
   read-xml -cd ',' -r

5) Verificacao de Digitos Verificadores (padrao: ligado) e sanitizacao:
   # Verificacao nao destrutiva no stderr (mantem CSV/XLSX 100% fieis ao XML):
   read-xml -catrb --dv-chaves=false --dv-cpfs=false
   read-xml -catrb --sem-dv

   # Preserva escapes literais (\\n, \\r, \\t) com -k ou colapsa espacos:
   read-xml -catrk --collapse-spaces

6) Auditoria nativa, inspecao de schemas e nos XML:
   # Verifica tags XML nao mapeadas nas structs Rust (streaming SAX):
   read-xml -C -p pasta_xmls/

   # Infere struct Rust serde ou lista caminhos de nos de um XML:
   read-xml -s nota_ficticia.xml > struct_gerada.rs
   read-xml -n nota_ficticia.xml

   # Exibe exemplos completos do motor de auditoria XML x CSV:
   read-xml audit -X

7) Integracao com cruzamento-fiscal:
   read-xml -catrb --collapse-spaces
   cruzamento-fiscal -e \"Info do Contribuinte EFD Contribuicoes.csv\"
";

fn print_examples() {
    println!(
        "{} v{} — leitura recursiva em streaming de XMLs fiscais (NF-e/CT-e/e-Financeira)",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    );
    println!("Claudio F S Rodrigues <claudiofsrodrigues@gmail.com>\n");
    print!("{GENERAL_EXAMPLES}");
}

fn print_audit_examples() {
    println!(
        "{} audit v{} — auditoria independente XML (fonte da verdade) x CSV",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    );
    println!("Claudio F S Rodrigues <claudiofsrodrigues@gmail.com>\n");
    println!("EXEMPLOS TIPICOS E COMPLETOS DE AUDITORIA (dados ficticios)\n");
    println!("{AUDIT_EXAMPLES}");
    println!(
        "\nOpcoes adicionais uteis:\n  \
         --mostrar-xml           Exibe blocos XML relevantes indentados mesmo sem divergencia\n  \
         --collapse-spaces       Aceita diferencas causadas por multiplos espacos consecutivos\n  \
         --strict-spaces         Exige correspondencia exata de espacos consecutivos\n  \
         --sem-grafo             Compara apenas chaves literais do proprio XML (sem DSU)\n  \
         --sem-dv / --dv-*=false Desativa checagem de digitos verificadores na auditoria\n  \
         -q, --quiet             Saida compacta com balanco final\n  \
         --fail-fast             Interrompe na primeira divergencia encontrada"
    );
}

/// Comandos de nível superior. A ausência de subcomando preserva a CLI histórica.
#[derive(Subcommand, Debug)]
pub enum RootCommand {
    /// Auditoria independente de documentos fiscais (XML como fonte de verdade).
    #[command(after_help = AUDIT_EXAMPLES)]
    Audit(AuditArgs),
}

const AUDIT_EXAMPLES: &str = "\
Exemplos de uso (dados ficticios):
  # Auditar uma chave (detecta automaticamente documentos_fiscais-nfes.csv ou -ctes.csv no diretorio):
  read-xml audit -k 35260111111111000191550010000001231000000123 -c pasta_csvs/ -x pasta_xmls/
  read-xml audit chave 35260111111111000191550010000001231000000123 csv pasta_csvs/ xml pasta_xmls/

  # Inspecionar o XML original completo de uma chave sem precisar de CSV:
  read-xml audit -k 35260111111111000191550010000001231000000123 -x pasta_xmls/ --inspecionar-xml

  # Auditar exibindo todas as tags XML originais indentadas no terminal:
  read-xml audit -k 35260111111111000191550010000001231000000123 -c pasta_csvs/ -x pasta_xmls/ --mostrar-xml-completo

  # Amostra deterministica (ex.: 200 NF-es com >= 20 itens, exibindo apenas o 1o divergente):
  read-xml audit -a 200 -s 12345 -z 20 -t nfe -c pasta_csvs/ -x pasta_xmls/ --primeiro-divergente

  # Amostra estratificada (20% maiores em no de itens) com ranking de colunas e exportacao das divergentes:
  read-xml audit amostra documentos_fiscais-nfes.csv -a 50 -p 20 -s 1973 --so-divergentes --resumo-colunas --salvar-divergencias div.txt

  # Auditar grafo DSU de CT-es (direto via -g ou subcomando grafo):
  read-xml audit -g -a 30 -s 1973 -c pasta_csvs/ -x pasta_xmls/ --so-divergentes
  read-xml audit grafo 35260111111111000191570010000004561000000456 -c pasta_csvs/ -x pasta_xmls/
";

#[derive(clap::Args, Debug, Default)]
pub struct AuditArgs {
    #[command(subcommand)]
    pub command: Option<AuditCommand>,
    #[command(flatten)]
    pub options: AuditOptions,
}

/// Operações disponíveis no grupo `audit`.
#[derive(Subcommand, Debug)]
pub enum AuditCommand {
    /// Audita uma ou mais chaves comparando o XML com o CSV.
    Chave(AuditKeyArgs),
    /// Seleciona e audita uma amostra determinística de chaves do CSV.
    Amostra(AuditSampleArgs),
    /// Audita relações e correlações transitivas de CT-e via grafo DSU.
    Grafo(AuditGraphArgs),
}

#[derive(clap::Args, Debug, Default)]
pub struct AuditKeyArgs {
    /// Chave(s), arquivo CSV ou pares `csv DIR` / `xml DIR`.
    #[arg(value_name = "CHAVE_OU_CSV", num_args = 0..)]
    pub args: Vec<String>,
}

#[derive(clap::Args, Debug, Default)]
pub struct AuditSampleArgs {
    /// Arquivo CSV ou diretório contendo `documentos_fiscais-nfes.csv` / `-ctes.csv`.
    #[arg(value_name = "CSV_OU_DIR")]
    pub csv: Option<PathBuf>,
}

#[derive(clap::Args, Debug, Default)]
pub struct AuditGraphArgs {
    /// Chave(s) CT-e opcionais e/ou CSV (ou diretório).
    #[arg(value_name = "CHAVE_OU_CSV", num_args = 0..)]
    pub args: Vec<String>,
}

#[derive(clap::Args, Debug, Default, Clone)]
pub struct AuditOptions {
    /// Chave fiscal de 44 dígitos ou alfanuméricos (pode repetir -k).
    #[arg(short = 'k', long = "key", value_name = "CHAVE", global = true, action = ArgAction::Append)]
    pub keys: Vec<String>,

    /// Arquivo CSV ou diretório onde procurar `documentos_fiscais-nfes.csv` e `-ctes.csv` (padrão: `.`).
    #[arg(short = 'c', long = "csv", value_name = "CAMINHO", global = true)]
    pub csv_path: Option<PathBuf>,

    /// Arquivo `.zip`/`.xml` ou diretório onde procurar XMLs recursivamente (pode repetir -x / -d; padrão: `.`).
    #[arg(
        short = 'x',
        short_alias = 'd',
        long = "xml",
        visible_alias = "dir",
        value_name = "CAMINHO",
        global = true,
        action = ArgAction::Append
    )]
    pub xml: Vec<PathBuf>,

    /// Quantidade de chaves na auditoria por amostragem.
    #[arg(
        short = 'a',
        short_alias = 'n',
        long = "amostra",
        value_name = "N",
        global = true
    )]
    pub amostra: Option<usize>,

    /// Ativa auditoria do grafo DSU de correlações CT-e <-> NF-e / CT-e <-> CT-e.
    #[arg(short = 'g', long = "grafo", global = true)]
    pub grafo: bool,

    /// Não constrói o grafo DSU (compara apenas chaves literais do próprio XML).
    #[arg(long = "sem-grafo", global = true)]
    pub sem_grafo: bool,

    /// Semente para seleção reproduzível (padrão: 0).
    #[arg(short = 's', long = "seed", value_name = "SEED", global = true)]
    pub seed: Option<u64>,

    /// Número mínimo de itens por NF-e na amostragem (padrão: 0).
    #[arg(short = 'z', long = "min-itens", value_name = "Z", global = true)]
    pub min_itens: Option<usize>,

    /// Porcentagem (0 a 100) das vagas reservada às NF-es com mais itens na amostra.
    #[arg(short = 'p', long = "porcentagem", value_name = "PCT", global = true)]
    pub porcentagem: Option<f64>,

    /// Filtra o tipo documental durante a seleção/resolução de CSV: nfe ou cte.
    #[arg(short = 't', long = "tipo", value_parser = ["nfe", "cte"], global = true)]
    pub tipo: Option<String>,

    /// Diretório-base quando -x/-d não for informado (padrão: `.`).
    #[arg(short = 'b', long = "base", value_name = "DIR", global = true)]
    pub base: Option<PathBuf>,

    /// Aceita diferenças causadas apenas por espaços consecutivos.
    #[arg(long = "collapse-spaces", global = true)]
    pub collapse_spaces: bool,

    /// Exige correspondência exata de espaços consecutivos.
    #[arg(long = "strict-spaces", global = true)]
    pub strict_spaces: bool,

    /// Exibe somente documentos e itens divergentes com suas tags XML.
    #[arg(long = "so-divergentes", visible_alias = "conflitantes", global = true)]
    pub conflitantes: bool,

    /// Exibe os blocos XML originais relevantes (fonte da verdade) mesmo sem divergência.
    #[arg(long = "mostrar-xml", visible_alias = "exibir-xml", global = true)]
    pub mostrar_xml: bool,

    /// Exibe o documento XML original completo (decodificado) com todas as tags.
    #[arg(
        long = "mostrar-xml-completo",
        visible_alias = "xml-completo",
        global = true
    )]
    pub mostrar_xml_completo: bool,

    /// Exibe apenas o primeiro documento XML divergente encontrado e interrompe a busca.
    #[arg(long = "primeiro-divergente", global = true)]
    pub primeiro_divergente: bool,

    /// Localiza e exibe o XML original da(s) chave(s) sem exigir arquivo CSV.
    #[arg(long = "inspecionar-xml", global = true)]
    pub inspecionar_xml: bool,

    /// Salva as chaves divergentes em arquivo texto (uma chave por linha, sem aspas).
    #[arg(long = "salvar-divergencias", value_name = "ARQUIVO", global = true)]
    pub salvar_divergencias: Option<PathBuf>,

    /// Exibe ranking de colunas com divergências ao auditar múltiplas chaves.
    #[arg(long = "resumo-colunas", global = true)]
    pub resumo_colunas: bool,

    /// Modo silencioso: exibe apenas divergências resumidas e o balanço final.
    #[arg(short = 'q', long = "quiet", global = true)]
    pub quiet: bool,

    /// Interrompe a auditoria imediatamente na primeira divergência encontrada.
    #[arg(long = "fail-fast", global = true)]
    pub fail_fast: bool,
}

impl AuditOptions {
    pub fn seed_val(&self) -> u64 {
        self.seed.unwrap_or(0)
    }

    pub fn min_itens_val(&self) -> usize {
        self.min_itens.unwrap_or(0)
    }

    pub fn porcentagem_val(&self) -> f64 {
        self.porcentagem.unwrap_or(0.0)
    }

    pub fn base_dir(&self) -> PathBuf {
        self.base.clone().unwrap_or_else(|| PathBuf::from("."))
    }
}

#[cfg(test)]
mod audit_cli_tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn parses_direct_audit_flags_with_fictitious_keys() {
        let args = Arguments::try_parse_from([
            "read-xml",
            "audit",
            "-k",
            "35260111111111000191550010000001231000000123",
            "-c",
            "pasta_csv",
            "-x",
            "pasta_xml",
            "-a",
            "10",
            "-g",
            "--mostrar-xml-completo",
            "--primeiro-divergente",
            "--resumo-colunas",
        ])
        .expect("CLI deve aceitar flags diretas em audit");
        let Some(RootCommand::Audit(audit)) = args.command else {
            panic!("subcomando audit esperado");
        };
        assert!(audit.command.is_none());
        assert_eq!(audit.options.keys.len(), 1);
        assert_eq!(audit.options.csv_path, Some(PathBuf::from("pasta_csv")));
        assert_eq!(audit.options.xml, vec![PathBuf::from("pasta_xml")]);
        assert_eq!(audit.options.amostra, Some(10));
        assert!(audit.options.grafo);
        assert!(audit.options.mostrar_xml_completo);
        assert!(audit.options.primeiro_divergente);
        assert!(audit.options.resumo_colunas);
    }

    #[test]
    fn parses_subcommand_audit_chave_with_csv_xml_tokens_and_global_flags() {
        let args = Arguments::try_parse_from([
            "read-xml",
            "audit",
            "chave",
            "35260111111111000191550010000001231000000123",
            "csv",
            "pasta_csv",
            "xml",
            "pasta_xml",
            "--so-divergentes",
        ])
        .expect("CLI deve aceitar tokens csv/xml e flags globais apos subcomando");
        let Some(RootCommand::Audit(audit)) = args.command else {
            panic!("subcomando audit esperado");
        };
        let Some(AuditCommand::Chave(key_args)) = audit.command else {
            panic!("subcomando chave esperado");
        };
        assert_eq!(key_args.args.len(), 5);
        assert!(audit.options.conflitantes);
    }

    #[test]
    fn parses_sample_with_n_alias_and_d_alias() {
        let args = Arguments::try_parse_from([
            "read-xml",
            "audit",
            "amostra",
            "documentos_ficticios.csv",
            "-n",
            "30",
            "-s",
            "1973",
            "-z",
            "3",
            "-p",
            "20",
            "-d",
            "xmls",
        ])
        .expect("CLI deve aceitar aliases -n e -d");
        let Some(RootCommand::Audit(audit)) = args.command else {
            panic!("subcomando audit esperado");
        };
        assert_eq!(audit.options.amostra, Some(30));
        assert_eq!(audit.options.seed_val(), 1973);
        assert_eq!(audit.options.min_itens_val(), 3);
        assert!((audit.options.porcentagem_val() - 20.0).abs() < f64::EPSILON);
        assert_eq!(audit.options.xml, vec![PathBuf::from("xmls")]);
    }

    #[test]
    fn parses_exemplos_flag_on_root_and_audit() {
        let root = Arguments::try_parse_from(["read-xml", "-X"]).unwrap();
        assert!(root.exemplos && root.command.is_none());

        let audit = Arguments::try_parse_from(["read-xml", "audit", "-X"]).unwrap();
        assert!(audit.exemplos && matches!(audit.command, Some(RootCommand::Audit(_))));

        let sub = Arguments::try_parse_from(["read-xml", "audit", "chave", "--exemplos"]).unwrap();
        assert!(sub.exemplos && matches!(sub.command, Some(RootCommand::Audit(_))));
    }

    #[test]
    fn parses_dv_flags_with_defaults_false_and_sem_dv() {
        let def = Arguments::try_parse_from(["read-xml"]).unwrap();
        assert!(def.dv_chaves && def.dv_cnpjs && def.dv_cpfs && !def.sem_dv);

        let off = Arguments::try_parse_from([
            "read-xml",
            "--dv-chaves=false",
            "--dv-cnpjs=false",
            "--dv-cpfs=false",
        ])
        .unwrap();
        assert!(!off.dv_chaves && !off.dv_cnpjs && !off.dv_cpfs);

        let sem = Arguments::try_parse_from([
            "read-xml",
            "audit",
            "-k",
            "35260111111111000191550010000001231000000123",
            "--sem-dv",
        ])
        .unwrap();
        assert!(sem.sem_dv);
    }

    #[test]
    fn audit_csv_nao_colide_com_csv_booleano_da_raiz() {
        Arguments::command().debug_assert();
        let args = Arguments::try_parse_from([
            "read-xml",
            "audit",
            "-k",
            "35260111111111000191550010000001231000000123",
            "-c",
            "pasta_ficticia",
            "-x",
            "xmls_ficticios",
        ])
        .expect("audit -c DIR deve parsear");
        assert!(!args.csv);
        let Some(RootCommand::Audit(audit)) = args.command else {
            panic!("audit esperado")
        };
        assert_eq!(
            audit.options.csv_path,
            Some(PathBuf::from("pasta_ficticia"))
        );
    }
}
