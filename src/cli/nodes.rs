use crate::{XmlParserError, XmlParserResult, XmlPathExt};
use quick_xml::events::{BytesStart, Event};
use std::{collections::HashMap, path::Path};

fn process_attributes(
    seen: &mut HashMap<String, usize>,
    path: &mut Vec<String>,
    node: BytesStart,
) -> XmlParserResult<()> {
    path.push("@attribute".into());

    for attribute in node.attributes() {
        let attr = attribute
            .map_err(|e| XmlParserError::InvalidDocument(format!("Atributo XML inválido: {e}")))?;
        path.push(format!("{:?}", attr.key.into_inner().to_string()));
        *seen.entry(path.join(" / ")).or_insert(0) += 1;
        path.pop();
    }

    path.pop();
    Ok(())
}

fn print_results(seen: &HashMap<String, usize>, counter: usize) {
    let mut keys: Vec<&String> = seen.keys().collect();
    keys.sort();

    for item in keys {
        if let Some(count) = seen.get(item) {
            println!("{item}: {count:?}");
        }
    }

    println!("Found not considered nodes: {counter}");
}

pub fn print_nodes(xml_path: &Path) -> XmlParserResult<()> {
    let mut reader = xml_path.open_xml_reader()?;
    let mut path = Vec::new();
    let mut seen = HashMap::new();
    let mut buffer = Vec::new();
    let mut counter = 0;

    loop {
        match reader.read_event_into(&mut buffer) {
            Err(error) => {
                println!("{error}");
                break;
            }
            Ok(Event::Eof) => {
                println!("Completed.");
                break;
            }
            Ok(Event::Start(node)) => {
                path.push(format!("{:?}", node.name().into_inner()));
                *seen.entry(path.join(" / ")).or_insert(0) += 1;
                process_attributes(&mut seen, &mut path, node)?;
            }
            Ok(Event::End(_)) => {
                path.pop();
            }
            Ok(Event::Text(e)) => {
                path.push(e.into_inner().into_owned());
                *seen.entry(path.join(" / ")).or_insert(0) += 1;
                path.pop();
            }
            Ok(Event::Empty(node)) => {
                path.push(format!("{:?}", node.name().into_inner()));
                *seen.entry(path.join(" / ")).or_insert(0) += 1;
                process_attributes(&mut seen, &mut path, node)?;
                path.pop();
            }
            Ok(_) => counter += 1,
        }

        buffer.clear();
    }

    print_results(&seen, counter);
    Ok(())
}
