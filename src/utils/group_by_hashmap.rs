use rayon::prelude::*;
use std::collections::HashMap;

pub trait GetKey {
    fn get_chave(&self) -> Option<String>;
}

/// Extensão para agrupar slices por chave em paralelo via Rayon (`HashMap<String, Vec<&T>>`).
pub trait GroupByHashMapExt<Structure> {
    fn group_by_hashmap_key_vector_v2(&self) -> HashMap<String, Vec<&Structure>>;
}

impl<Structure> GroupByHashMapExt<Structure> for [Structure]
where
    Structure: GetKey + Send + Sync,
{
    fn group_by_hashmap_key_vector_v2(&self) -> HashMap<String, Vec<&Structure>> {
        self.par_iter()
            .flat_map(|structure| structure.get_chave().map(|chave| (chave, structure)))
            .fold(
                HashMap::new,
                |mut acc: HashMap<String, Vec<&Structure>>, (key, value)| {
                    acc.entry(key).or_default().push(value);
                    acc
                },
            )
            .reduce(HashMap::new, |mut acc, map| {
                for (key, values) in map {
                    acc.entry(key).or_default().extend(values);
                }
                acc
            })
    }
}

#[cfg(test)]
mod group_by {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Teste1 {
        cte: Option<String>,
        valor: f64,
    }

    impl Teste1 {
        fn new(cte: &str, valor: f64) -> Self {
            Teste1 {
                cte: Some(cte.to_string()),
                valor,
            }
        }
    }

    impl GetKey for Teste1 {
        fn get_chave(&self) -> Option<String> {
            self.cte.clone()
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    struct Teste2 {
        nfe: Option<String>,
        valor: f64,
    }

    impl Teste2 {
        fn new(nfe: &str, valor: f64) -> Self {
            Teste2 {
                nfe: Some(nfe.to_string()),
                valor,
            }
        }
    }

    impl GetKey for Teste2 {
        fn get_chave(&self) -> Option<String> {
            self.nfe.clone()
        }
    }

    #[test]
    fn group_by_hashmap() {
        let vec_a = [
            Teste1::new("cte1", 10.0),
            Teste1::new("cte2", 20.0),
            Teste1 {
                cte: None,
                valor: 20.0,
            },
            Teste1::new("cte1", 40.0),
            Teste1::new("cte2", 70.0),
            Teste1::new("cte1", 60.0),
            Teste1::new("cte3", 20.0),
            Teste1::new("cte2", 70.0),
        ];

        let vec_b = [
            Teste2::new("nfe1", 10.0),
            Teste2::new("nfe2", 20.0),
            Teste2 {
                nfe: None,
                valor: 20.0,
            },
            Teste2::new("nfe2", 50.0),
        ];

        let result_a = vec_a.group_by_hashmap_key_vector_v2();
        let result_b = vec_b.group_by_hashmap_key_vector_v2();

        assert_eq!(result_a["cte1"], vec![&vec_a[0], &vec_a[3], &vec_a[5]]);
        assert_eq!(result_a["cte2"], vec![&vec_a[1], &vec_a[4], &vec_a[7]]);
        assert_eq!(result_a["cte3"], vec![&vec_a[6]]);
        assert_eq!(result_b["nfe1"], vec![&vec_b[0]]);
        assert_eq!(result_b["nfe2"], vec![&vec_b[1], &vec_b[3]]);
    }
}
