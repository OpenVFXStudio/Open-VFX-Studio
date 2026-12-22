//! SHA-1 (RFC 3174), for one use: git names a file by it, and Hugging Face gives that name for each small file of a
//! repository ([`super::checked`]). Not for anything of OVS's own.

pub(super) struct Sha1 {
    state: [u32; 5],
    len: u64,
    block: [u8; 64],
    have: usize,
}

impl Sha1 {
    /// The name git gives a file of `size` bytes: these come before it.
    pub fn of_blob(size: u64) -> Sha1 {
        let mut s = Sha1 {
            state: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0],
            len: 0,
            block: [0; 64],
            have: 0,
        };
        s.update(format!("blob {size}\0").as_bytes());
        s
    }

    pub fn update(&mut self, mut bytes: &[u8]) {
        self.len += bytes.len() as u64;
        while !bytes.is_empty() {
            let n = bytes.len().min(64 - self.have);
            self.block[self.have..self.have + n].copy_from_slice(&bytes[..n]);
            self.have += n;
            bytes = &bytes[n..];
            if self.have == 64 {
                self.round();
                self.have = 0;
            }
        }
    }

    fn round(&mut self) {
        let mut w = [0u32; 80];
        for (i, b) in self.block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (i, w) in w.into_iter().enumerate() {
            let (f, k) = match i {
                0..20 => ((b & c) | (!b & d), 0x5A827999),
                20..40 => (b ^ c ^ d, 0x6ED9EBA1),
                40..60 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = (a.rotate_left(5))
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (s, x) in self.state.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(x);
        }
    }

    /// Lowercase hex.
    pub fn done(mut self) -> String {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.have != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        self.state.iter().map(|s| format!("{s:08x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `git hash-object` says of the same bytes.
    #[test]
    fn it_names_a_file_as_git_does() {
        let name = |b: &[u8]| {
            let mut s = Sha1::of_blob(b.len() as u64);
            b.chunks(7).for_each(|c| s.update(c));
            s.done()
        };
        assert_eq!(name(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
        assert_eq!(name(b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a");
        // Every length around the end of a block.
        for (n, want) in GIT {
            assert_eq!(name(&vec![b'a'; *n]), *want, "{n}");
        }
    }

    const GIT: &[(usize, &str)] = &[
        (45, "69ce1347bb079586eb6ea14ab5116f835ef29639"),
        (46, "50b3bbe915fe104dbbb6786fdcfa310bcfc25d4e"),
        (47, "5e3bf7e629b4908cce461530c17a64365cb47303"),
        (53, "db4a0b7d4bdb355db58cf4c9a6500267ea087770"),
        (54, "60704cd2c753c0419b5d235cbf244ec4c696cded"),
        (55, "d1985ddc2983785702b9a90effd5aff2f7cfdca4"),
        (63, "487e57f9763ebddbed2027c4452510c0ae0f95ff"),
        (64, "71b7a71962774fa5c721e1163f935cb61a0e09e6"),
        (1000, "a50be72b20f0e3f078d252e8e56b11b4bec67509"),
        (100000, "94bc76618de566c4e568aaf031cce7cef592d868"),
    ];
}
