use rand::rngs::OsRng;
use rand::RngCore;

use crate::error::IndexError;

/// Fixed-width record database suitable for 2-server information-theoretic XOR-PIR.
#[derive(Debug, Clone)]
pub struct PirDatabase {
    records: Vec<Vec<u8>>,
    record_len: usize,
}

impl PirDatabase {
    /// Builds a PIR database by zero-padding all records to `max_len`.
    pub fn from_records(raw_records: Vec<Vec<u8>>) -> Result<Self, IndexError> {
        if raw_records.is_empty() {
            return Err(IndexError::Pir(
                "PIR database requires at least one record".to_string(),
            ));
        }
        let record_len = raw_records.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
        let records = raw_records
            .into_iter()
            .map(|mut r| {
                r.resize(record_len, 0);
                r
            })
            .collect();
        Ok(Self {
            records,
            record_len,
        })
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn record_len(&self) -> usize {
        self.record_len
    }

    pub fn get_plain(&self, index: usize) -> Option<&[u8]> {
        self.records.get(index).map(|v| v.as_slice())
    }
}

/// Non-colluding PIR shard server holding a replica of `PirDatabase`.
#[derive(Debug, Clone)]
pub struct PirShardServer {
    db: PirDatabase,
}

impl PirShardServer {
    pub fn new(db: PirDatabase) -> Self {
        Self { db }
    }

    pub fn num_records(&self) -> usize {
        self.db.len()
    }

    /// Evaluates a bitmask query against the local database by XORing all selected records.
    ///
    /// A single server sees only a uniformly random bitmask and learns zero information
    /// about which index the client is retrieving.
    pub fn answer(&self, query_mask: &[u8]) -> Result<Vec<u8>, IndexError> {
        let expected_bytes = mask_byte_len(self.db.len());
        if query_mask.len() != expected_bytes {
            return Err(IndexError::Pir(format!(
                "invalid PIR query mask length: expected {}, got {}",
                expected_bytes,
                query_mask.len()
            )));
        }

        let mut acc = vec![0u8; self.db.record_len()];
        for (idx, record) in self.db.records.iter().enumerate() {
            let byte = query_mask[idx / 8];
            let bit = (byte >> (idx % 8)) & 1;
            if bit == 1 {
                for (a, r) in acc.iter_mut().zip(record.iter()) {
                    *a ^= *r;
                }
            }
        }
        Ok(acc)
    }
}

/// Client-side 2-server XOR-PIR query generator and response reconstructor.
pub struct PirClient;

impl PirClient {
    /// Generates two statistically independent query bitmasks `(mask_a, mask_b)` such that
    /// `mask_a ^ mask_b` has only bit `target_index` set to `1`.
    pub fn create_queries(
        num_records: usize,
        target_index: usize,
    ) -> Result<(Vec<u8>, Vec<u8>), IndexError> {
        if num_records == 0 || target_index >= num_records {
            return Err(IndexError::Pir(format!(
                "PIR target_index {} out of bounds for {} records",
                target_index, num_records
            )));
        }

        let len = mask_byte_len(num_records);
        let mut mask_a = vec![0u8; len];
        OsRng.fill_bytes(&mut mask_a);

        let mut mask_b = mask_a.clone();
        mask_b[target_index / 8] ^= 1u8 << (target_index % 8);
        Ok((mask_a, mask_b))
    }

    /// Reconstructs the target record by XORing the two shard responses.
    pub fn reconstruct(resp_a: &[u8], resp_b: &[u8]) -> Result<Vec<u8>, IndexError> {
        if resp_a.len() != resp_b.len() {
            return Err(IndexError::Pir(
                "PIR shard response length mismatch".to_string(),
            ));
        }
        Ok(resp_a
            .iter()
            .zip(resp_b.iter())
            .map(|(a, b)| a ^ b)
            .collect())
    }
}

/// Convenience helper executing a full 2-shard XOR-PIR lookup.
pub fn query_two_shards(
    shard_a: &PirShardServer,
    shard_b: &PirShardServer,
    target_index: usize,
) -> Result<Vec<u8>, IndexError> {
    if shard_a.num_records() != shard_b.num_records() {
        return Err(IndexError::Pir(
            "PIR shards have mismatched record counts".to_string(),
        ));
    }
    let (mask_a, mask_b) = PirClient::create_queries(shard_a.num_records(), target_index)?;
    let resp_a = shard_a.answer(&mask_a)?;
    let resp_b = shard_b.answer(&mask_b)?;
    PirClient::reconstruct(&resp_a, &resp_b)
}

fn mask_byte_len(num_records: usize) -> usize {
    num_records.div_ceil(8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_two_server_xor_pir_retrieval_and_indistinguishability() {
        let records = vec![
            b"dns:example.com=93.184.216.34".to_vec(),
            b"dns:torproject.org=116.202.120.166".to_vec(),
            b"dns:eff.org=173.239.79.196".to_vec(),
            b"blocklist:tracker.doubleclick.net".to_vec(),
            b"blocklist:telemetry.example".to_vec(),
        ];
        let db = PirDatabase::from_records(records.clone()).unwrap();
        let shard_a = PirShardServer::new(db.clone());
        let shard_b = PirShardServer::new(db.clone());

        for target in 0..records.len() {
            let (mask_a, mask_b) = PirClient::create_queries(records.len(), target).unwrap();
            // masks differ at exactly 1 bit (the target index)
            let diff_bits: u32 = mask_a
                .iter()
                .zip(mask_b.iter())
                .map(|(a, b)| (a ^ b).count_ones())
                .sum();
            assert_eq!(diff_bits, 1);

            let resp_a = shard_a.answer(&mask_a).unwrap();
            let resp_b = shard_b.answer(&mask_b).unwrap();
            let recovered = PirClient::reconstruct(&resp_a, &resp_b).unwrap();
            assert_eq!(recovered, db.get_plain(target).unwrap());
        }

        let direct = query_two_shards(&shard_a, &shard_b, 2).unwrap();
        assert_eq!(direct, db.get_plain(2).unwrap());
    }
}
