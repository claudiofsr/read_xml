//! # Algoritmos de Grafos e Fecho Transitivo Fiscal
//!
//! Modela as relações entre CT-es (subcontratações, redespachos, complementares)
//! e mapeia a relação bipartida CT-e <-> NF-e via Union-Find (DSU).

use serde::{Deserialize, Serialize};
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

#[derive(Debug, Default, Serialize, Deserialize)]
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

        // Barreira estrita: só aceita chaves válidas e arestas cujo código
        // de modelo (posições 20..22 da chave de 44 caracteres) seja idêntico.
        // A comparação textual também contempla modelos ainda não enumerados
        // em ModeloDoc. Chaves inválidas nunca entram no DSU.
        for (u_str, neighbors) in adj {
            let Some(u_key) = crate::Chave::from_raw(u_str.as_str()) else {
                continue;
            };
            let u = intern(u_str.as_str(), &mut key_to_id, &mut id_to_key, &mut dsu);
            for v_str in neighbors {
                let Some(v_key) = crate::Chave::from_raw(v_str.as_str()) else {
                    continue;
                };
                if v_key.modelo() != u_key.modelo() {
                    continue;
                }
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
