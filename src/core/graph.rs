//! # Algoritmos de Grafos e Fecho Transitivo Fiscal
//!
//! Modela as relações entre CT-es (subcontratações, redespachos, complementares)
//! e mapeia a relação bipartida CT-e <-> NF-e via Union-Find (DSU).

use std::{cmp::Ordering, collections::HashMap};

/// Identificador de documento fiscal para correlação indexada por validade/cancelamento.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyDoc {
    pub chave: String,
    pub valido: bool,
}

impl KeyDoc {
    pub fn new<T>(chave: T, valido: bool) -> Self
    where
        T: ToString,
    {
        Self {
            chave: chave.to_string(),
            valido,
        }
    }
}

/// # Estrutura Disjoint-Set Union (DSU / Union-Find)
///
/// Implementação de conjuntos disjuntos de alta performance utilizada para encontrar
/// **Componentes Conexas** (grupos de documentos correlacionados) em tempo quase linear O(V + E).
///
/// ---
///
/// ## A Metáfora Didática: O "Líder de Turma"
///
/// Pense em cada documento fiscal (CT-e) como uma pessoa em um pátio:
///
/// 1. **Início**: Cada pessoa forma um grupo de um integrante só e é a líder de si mesma.
/// 2. **União (union)**: Se o CT-e A cita o CT-e B (ex: subcontratação), eles dão as mãos.
///    O líder do grupo de A passa a reconhecer o líder do grupo de B.
/// 3. **Transitividade**: Se o CT-e B cita o CT-e C (ex: complemento), o grupo de B se une ao de C.
///    Automaticamente, A, B e C agora pertencem **à mesma roda**.
/// 4. **Busca (find) com Compressão de Caminho**: Quando perguntamos a qualquer membro quem é seu líder supremo,
///    ele responde e já ajusta seu ponteiro para apontar diretamente para o líder principal, eliminando intermediários.
///
/// ---
///
/// ## O Problema do Grafo Fiscal Brasileiro
///
/// Na legislação de transportes da SEFAZ, as relações entre CT-es formam uma **Relação de Equivalência**:
/// * **Simetria:** Se o documento A referencia B, então B está relacionado a A.
/// * **Transitividade:** Se A relaciona com B, e B com C, então A relaciona com C.
///
/// ```text
/// Entrada Bruta (Arestas no XML):
///    CTe_1 ────> CTe_2
///    CTe_2 ────> CTe_3
///    CTe_4 ────> CTe_5
///
/// Componentes Conexas Identificadas pelo DSU:
///    ┌────────────────────────────────┐      ┌─────────────────────────┐
///    │  Grupo 1: {CTe_1, CTe_2, CTe_3}│      │ Grupo 2: {CTe_4, CTe_5} │
///    └────────────────────────────────┘      └─────────────────────────┘
/// ```
///
/// ---
///
/// ## Mecânica Interna (Zero Alocações na Heap)
///
/// 1. **Indexação Inteira**: Cada chave textual de 44 dígitos é mapeada para um índice 0, 1, 2, ..., N-1.
/// 2. **Vetor de Pais (parent: Vec<usize>)**:
///
/// ```text
/// Estado Inicial (Cada nó é pai de si mesmo):
/// Índice:  [  0,   1,   2,   3,   4 ]
/// Parent:  [  0,   1,   2,   3,   4 ]
///
/// union(0, 1) -> Nó 0 passa a seguir o líder 1:
/// Parent:  [  1,   1,   2,   3,   4 ]
///
/// union(1, 2) -> Líder 1 passa a seguir o líder 2:
/// Parent:  [  1,   2,   2,   3,   4 ]
///
/// find(0) com Compressão -> Nó 0 descobre que o líder final é 2 e atualiza seu ponteiro direto:
/// Parent:  [  2,   2,   2,   3,   4 ]  <-- Consulta instantânea O(1)!
/// ```
#[derive(Debug, Clone, Default)]
struct DisjointSet {
    /// Aponta para o índice do elemento pai/representante do conjunto.
    parent: Vec<usize>,
    /// Altura aproximada da árvore do conjunto (usado na união por rank).
    rank: Vec<u8>,
}

impl DisjointSet {
    /// Cria uma nova floresta de conjuntos disjuntos onde cada elemento de 0..size é seu próprio líder.
    #[inline]
    fn make_set(&mut self) -> usize {
        let id = self.parent.len();
        self.parent.push(id);
        self.rank.push(0);
        id
    }

    /// Encontra o representante supremo (raiz) do conjunto ao qual o elemento `i` pertence.
    ///
    /// Aplica a técnica de **Compressão de Caminho (Path Compression)** de forma iterativa,
    /// fazendo com que todos os nós visitados apontem diretamente para a raiz.
    ///
    /// # Complexidade
    /// Amortizada O(alfa(N)), onde alfa é a Função Inversa de Ackermann (na prática, alfa(N) <= 4, ou seja, quase O(1)).
    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while root != self.parent[root] {
            root = self.parent[root];
        }

        // Compressão de caminho iterativa (segura contra estouro de pilha / stack overflow)
        let mut curr = i;
        while curr != root {
            let next = self.parent[curr];
            self.parent[curr] = root;
            curr = next;
        }

        root
    }

    /// Une os conjuntos que contêm os elementos `i` e `j`.
    ///
    /// Utiliza a heurística de **União por Rank (Union by Rank)**, acoplando a árvore de menor
    /// profundidade sob a raiz da árvore mais profunda, mantendo a estrutura equilibrada.
    #[inline]
    fn union(&mut self, i: usize, j: usize) {
        let root_i = self.find(i);
        let root_j = self.find(j);

        if root_i != root_j {
            match self.rank[root_i].cmp(&self.rank[root_j]) {
                Ordering::Less => self.parent[root_i] = root_j,
                Ordering::Greater => self.parent[root_j] = root_i,
                Ordering::Equal => {
                    self.parent[root_i] = root_j;
                    self.rank[root_j] = self.rank[root_j].saturating_add(1);
                }
            }
        }
    }
}

/// Resultado compacto das componentes conexas de CT-es via DSU em `O(V)` de memória.
///
/// Evita a explosão quadrática `O(k²)` da materialização de cliques completos quando uma
/// cadeia de subcontratação/redespacho envolve dezenas ou centenas de CT-es.
/// Resumo pré-calculado de NF-es por componente DSU: `(chaves, ncm_descricao, valor_total)`.
pub type CachedCompNfeSummary = Option<(Vec<String>, Vec<String>, Option<f64>)>;

#[derive(Debug, Default)]
pub struct CteComponents {
    /// Mapeia cada chave de CT-e participante para o índice de sua componente (`0..components.len()`).
    pub cte_to_comp: HashMap<String, usize>,
    /// Lista ordenada e deduplicada de CT-es pertencentes a cada componente.
    pub components: Vec<Vec<String>>,
}

impl CteComponents {
    /// Calcula componentes conexas via DSU em `O(V + E * α(V))` tempo e `O(V)` RAM.
    /// Calcula componentes conexas via DSU em `O(V + E * α(V))` tempo e `O(V)` RAM.
    ///
    /// A união ocorre durante a leitura: nenhuma aresta é materializada em memória.
    /// Nós isolados (componentes de tamanho 1) não geram alocação de `String`.
    pub fn from_adj<'a, I, N>(adj: I) -> Self
    where
        I: IntoIterator<Item = (&'a String, N)>,
        N: IntoIterator<Item = &'a String>,
    {
        #[inline]
        fn intern<'a>(
            s: &'a str,
            key_to_id: &mut HashMap<&'a str, usize>,
            id_to_key: &mut Vec<&'a str>,
            dsu: &mut DisjointSet,
        ) -> usize {
            if let Some(&id) = key_to_id.get(s) {
                return id;
            }
            let id = dsu.make_set();
            key_to_id.insert(s, id);
            id_to_key.push(s);
            id
        }

        let mut key_to_id: HashMap<&'a str, usize> = HashMap::new();
        let mut id_to_key: Vec<&'a str> = Vec::new();
        let mut dsu = DisjointSet::default();

        // União durante a leitura: union(u, u) é no-op, dispensando o teste u != v.
        for (u_str, neighbors) in adj {
            let u = intern(u_str.as_str(), &mut key_to_id, &mut id_to_key, &mut dsu);
            for v_str in neighbors {
                let v = intern(v_str.as_str(), &mut key_to_id, &mut id_to_key, &mut dsu);
                dsu.union(u, v);
            }
        }

        // Agrupa por representante sem alocar: só &str até saber o tamanho da componente.
        let mut groups: HashMap<usize, Vec<&'a str>> = HashMap::new();
        for (id, &key) in id_to_key.iter().enumerate() {
            groups.entry(dsu.find(id)).or_default().push(key);
        }

        let mut cte_to_comp = HashMap::new();
        let mut components = Vec::with_capacity(groups.len());

        for mut members in groups.into_values() {
            if members.len() <= 1 {
                continue;
            }
            // Cada chave aparece uma única vez: ordenar basta, dedup é redundante.
            members.sort_unstable();
            let comp_id = components.len();
            let mut owned = Vec::with_capacity(members.len());
            for &m in &members {
                cte_to_comp.insert(m.to_string(), comp_id);
                owned.push(m.to_string());
            }
            components.push(owned);
        }

        Self {
            cte_to_comp,
            components,
        }
    }
}

//----------------------------------------------------------------------------//
//                                   Tests                                    //
//----------------------------------------------------------------------------//

// cargo test -- --help
// cargo test -- --nocapture
// cargo test -- --show-output

/// Regressão do caminho de produção (`CteComponents::from_adj`), usado por
/// `docs_fiscais::get_correlations` e `out_of_core::resolve_compact_graph`.
#[cfg(test)]
mod tests_from_adj_compacto {
    use super::*;
    use std::collections::{HashMap, HashSet};

    fn chave(i: usize) -> String {
        format!("{i:044}")
    }

    fn componentes(adj: &HashMap<String, HashSet<String>>) -> CteComponents {
        CteComponents::from_adj(adj.iter().map(|(k, v)| (k, v.iter())))
    }

    /// Cadeia longa: k CT-es encadeados formam UMA componente de k membros.
    /// Guarda contra materialização de cliques O(k²) e contra perda de transitividade.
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

    /// Singletons e auto-laços não geram componente nem entrada no índice.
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

    /// Oráculo ingênuo (DFS): as componentes do DSU devem coincidir com a busca
    /// em topologias variadas — par, cadeia, ciclo, estrela e grupos independentes.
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

        // Fecho simétrico + DFS.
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

    /// Topologias heterogêneas (singleton, par, cadeia, ciclo, estrela):
    /// cada componente contém exatamente seus membros, ordenados, sem vazamento.
    /// Porta para o caminho de produção a cobertura dos testes legados de expand_ctes.
    #[test]
    fn from_adj_grupos_heterogeneos_sem_vazamento() {
        let mut adj: HashMap<String, HashSet<String>> = HashMap::new();
        adj.insert(chave(0), HashSet::new()); // singleton
        let mut ligar = |a: usize, b: usize| {
            adj.entry(chave(a)).or_default().insert(chave(b));
        };
        ligar(1, 2); // par
        ligar(3, 4);
        ligar(4, 5); // cadeia
        ligar(6, 7);
        ligar(6, 8);
        ligar(8, 9);
        ligar(9, 10);
        ligar(10, 7); // ciclo
        for i in 12..=18 {
            ligar(11, i); // estrela: hub + 7 folhas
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

    /// Rede densa de 12 CT-es com ponte entre dois ramos: uma única componente.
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
}
