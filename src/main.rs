use execution_time::ExecutionTime;
use std::process::ExitCode;

use read_xml::*;

fn run_audit(args: &AuditArgs, dv_config: DvConfig) -> XmlParserResult<()> {
    audit::run(args, dv_config)
}

fn main() -> ExitCode {
    // 8 MiB por thread worker do Rayon para suportar XMLs profundamente aninhados.
    let _ = rayon::ThreadPoolBuilder::new()
        .stack_size(8 * 1024 * 1024)
        .build_global();

    let arguments = match Arguments::build() {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("\n[ERRO CRÍTICO ao processar argumentos]: {err}\n");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = run(&arguments) {
        eprintln!("\n[ERRO CRÍTICO]: {err}\n");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn run(arguments: &Arguments) -> XmlParserResult<()> {
    let timer = ExecutionTime::start();

    if let Some(RootCommand::Audit(audit_args)) = &arguments.command {
        let res = run_audit(audit_args, DvConfig::from_args(arguments));
        if arguments.time {
            eprintln!("Elapsed time: {}", timer.get_elapsed_time());
        }
        return res;
    }

    init_key_filter(arguments)?;

    let xml_entries = get_xml_entries(arguments)?;
    if xml_entries.is_empty() {
        eprintln!("Aviso: nenhum arquivo .zip ou .xml encontrado no caminho informado.");
        return Ok(());
    }

    if arguments.check {
        verificar_inconsistencias(&xml_entries)?;
        if arguments.time {
            eprintln!("Elapsed time: {}", timer.get_elapsed_time());
        }
        return Ok(());
    }

    if arguments.buffer {
        run_out_of_core(&xml_entries, arguments)?;
    } else {
        run_in_memory(&xml_entries, arguments)?;
    }

    print_key_filter_report(arguments);

    if arguments.time {
        eprintln!("Elapsed time: {}", timer.get_elapsed_time());
    }

    Ok(())
}

#[cfg(test)]
mod tests_main {
    use read_xml::format_file_size;

    #[test]
    fn test_format_file_size() {
        assert_eq!(format_file_size(512), "512 bytes");
        assert_eq!(format_file_size(2048), "2.00 KiB (2048 bytes)");
        assert_eq!(
            format_file_size(5 * 1024 * 1024),
            "5.00 MiB (5242880 bytes)"
        );
    }
}
