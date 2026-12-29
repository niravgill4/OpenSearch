#!/usr/bin/env python3
"""Builds assets/words.bin.zst, the word list and vectors behind `StaticEmbedder`.

    python3 -I tools/make_vectors.py glove-wiki-gigaword-100.gz assets/words.bin.zst

The input is the file attached to the `glove-wiki-gigaword-100` release of
https://github.com/RaRe-Technologies/gensim-data (see ATTRIBUTION.md).
Needs numpy and zstandard.

Steps: keep the 50,000 most frequent lower-case words made only of letters; give each
vector length 1; subtract the average vector and the few strongest shared directions
(they carry "how common is this word", not meaning); scale each vector so its largest
number is 31 and round to whole numbers. Only the direction of a vector matters, so no
scale is stored.

Layout before compression (little endian):
    "OSWV" | version u32 = 1 | count u32 | dim u32 | words_len u32
    words, UTF-8, one per line, most frequent first
    count * dim signed bytes
"""

import gzip
import hashlib
import struct
import sys

import numpy as np
import zstandard

WORDS = 50_000
REMOVED_COMPONENTS = 5
LEVELS = 31
EXPECTED_SHA256 = "4934d4708bf3d65f28fc984dbbfa18af9cbd2505d166a7258a1a957808559b43"


def main(source: str, target: str) -> None:
    with open(source, "rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    if digest != EXPECTED_SHA256:
        sys.exit(f"{source} is not the expected file (sha256 {digest})")

    words, rows = [], []
    with gzip.open(source, "rt", encoding="utf-8") as f:
        dim = int(next(f).split()[1])
        for line in f:
            word, rest = line.split(" ", 1)
            if not (word.isalpha() and word == word.lower() and len(word) <= 24):
                continue
            row = np.array(rest.split(), dtype=np.float64)
            if row.shape != (dim,):
                sys.exit(f"bad row for {word!r}")
            words.append(word)
            rows.append(row)
            if len(words) == WORDS:
                break

    vectors = np.array(rows)
    vectors /= np.linalg.norm(vectors, axis=1, keepdims=True)
    vectors -= vectors.mean(axis=0)
    _, _, directions = np.linalg.svd(vectors, full_matrices=False)
    top = directions[:REMOVED_COMPONENTS]
    vectors -= (vectors @ top.T) @ top
    peak = np.abs(vectors).max(axis=1, keepdims=True)
    quantised = np.round(vectors / np.maximum(peak, 1e-12) * LEVELS).astype(np.int8)

    text = "\n".join(words).encode("utf-8")
    header = struct.pack("<4sIIII", b"OSWV", 1, len(words), dim, len(text))
    raw = header + text + quantised.tobytes()
    packed = zstandard.ZstdCompressor(level=19, write_content_size=True).compress(raw)
    with open(target, "wb") as f:
        f.write(packed)
    print(f"{len(words)} words, {dim} numbers each, {len(raw)} -> {len(packed)} bytes")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
