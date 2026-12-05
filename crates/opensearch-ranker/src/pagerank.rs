/// Compressed Sparse Row (CSR) link graph for fast iterative PageRank computation.
pub struct CsrLinkGraph {
    num_docs: usize,
    row_ptr: Vec<usize>,
    col_idx: Vec<u32>,
    out_degree: Vec<u32>,
}

impl CsrLinkGraph {
    /// Builds a CSR link graph from `(source_doc_id, target_doc_id)` directed edges.
    pub fn from_edges(num_docs: usize, edges: &[(u32, u32)]) -> Self {
        let mut adj: Vec<Vec<u32>> = vec![Vec::new(); num_docs];
        for &(src, dst) in edges {
            if (src as usize) < num_docs && (dst as usize) < num_docs && src != dst {
                adj[src as usize].push(dst);
            }
        }

        let mut row_ptr = Vec::with_capacity(num_docs + 1);
        let mut col_idx = Vec::with_capacity(edges.len());
        let mut out_degree = Vec::with_capacity(num_docs);

        row_ptr.push(0);
        for mut targets in adj {
            targets.sort_unstable();
            targets.dedup();
            out_degree.push(targets.len() as u32);
            col_idx.extend_from_slice(&targets);
            row_ptr.push(col_idx.len());
        }

        Self {
            num_docs,
            row_ptr,
            col_idx,
            out_degree,
        }
    }

    /// Computes PageRank via power iteration with damping factor `alpha` (typically `0.85`).
    pub fn compute_pagerank(&self, alpha: f32, iterations: usize) -> Vec<f32> {
        if self.num_docs == 0 {
            return Vec::new();
        }
        let n = self.num_docs as f32;
        let mut rank = vec![1.0 / n; self.num_docs];
        let mut next = vec![0.0f32; self.num_docs];
        let base = (1.0 - alpha) / n;

        for _ in 0..iterations {
            next.fill(base);
            let mut dangling_sum = 0.0f32;

            for src in 0..self.num_docs {
                let deg = self.out_degree[src];
                if deg == 0 {
                    dangling_sum += rank[src];
                } else {
                    let contrib = alpha * rank[src] / (deg as f32);
                    let start = self.row_ptr[src];
                    let end = self.row_ptr[src + 1];
                    for &dst in &self.col_idx[start..end] {
                        next[dst as usize] += contrib;
                    }
                }
            }

            if dangling_sum > 0.0 {
                let dangling_share = alpha * dangling_sum / n;
                for r in &mut next {
                    *r += dangling_share;
                }
            }

            std::mem::swap(&mut rank, &mut next);
        }

        rank
    }
}
