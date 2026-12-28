use opensearch_vault::{Argon2Params, HybridKeypair, Vault, PAGE_PAYLOAD_SIZE};
use rand::{CryptoRng, RngCore};
use std::{env, fs, path::Path};

/// Emits 0, 1, 2, ... 250, 0, ... so the Blood side can replay the same "random" bytes.
struct CountingRng(u8);
impl RngCore for CountingRng {
    fn next_u32(&mut self) -> u32 { rand_core_u32(self) }
    fn next_u64(&mut self) -> u64 { (self.next_u32() as u64) | ((self.next_u32() as u64) << 32) }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for b in dest { *b = self.0; self.0 = (self.0 + 1) % 251; }
    }
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> { self.fill_bytes(dest); Ok(()) }
}
impl CryptoRng for CountingRng {}
fn rand_core_u32(r: &mut CountingRng) -> u32 { let mut b = [0u8; 4]; r.fill_bytes(&mut b); u32::from_le_bytes(b) }

fn write(dir: &Path, name: &str, bytes: &[u8]) { fs::write(dir.join(name), bytes).unwrap(); }

fn fixtures(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let mut rng = CountingRng(0);
    let kp = HybridKeypair::generate(&mut rng);
    let (ct, ss) = kp.public.encapsulate(&mut rng).unwrap();
    assert_eq!(ss.as_bytes(), kp.secret.decapsulate(&ct).unwrap().as_bytes());
    write(dir, "kem_pk.bin", &kp.public.to_bytes());
    write(dir, "kem_ct.bin", &ct.to_bytes());
    write(dir, "kem_ss.bin", ss.as_bytes());

    let path = dir.join("rust_vault.bin");
    let _ = fs::remove_file(&path);
    let tpm = [0x5Au8; 32];
    let params = Argon2Params { m_cost_kib: 1024, t_cost: 2, p_cost: 4 };
    let mut v = Vault::create(&path, b"written by rust", params, Some(&tpm)).unwrap();
    for n in 0..3u8 {
        let id = v.allocate_page().unwrap();
        let mut page = [n; PAGE_PAYLOAD_SIZE];
        page[..11].copy_from_slice(b"rust page !");
        page[10] = b'0' + n;
        v.write_page(id, &page).unwrap();
    }
    v.commit().unwrap();
}

/// Opens a vault the Blood version wrote and prints the start of every page.
fn read_vault(path: &str, pass: &str) {
    let mut v = Vault::open(path, pass.as_bytes(), None).unwrap();
    for id in 0..v.page_count() {
        let p = v.read_page(id).unwrap();
        println!("{id} {} {}", String::from_utf8_lossy(&p[..12]), p[PAGE_PAYLOAD_SIZE - 1]);
    }
}

fn main() {
    let a: Vec<String> = env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["fixtures", dir] => fixtures(Path::new(dir)),
        ["read-vault", path, pass] => read_vault(path, pass),
        _ => { eprintln!("usage: fixtures DIR | read-vault PATH PASS"); std::process::exit(2) }
    }
}
