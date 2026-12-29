# Word vectors: `words.bin.zst`

Made from **GloVe** (Global Vectors for Word Representation), `glove.6B`, 100 numbers per
word, trained on Wikipedia 2014 and Gigaword 5.

- Authors: Jeffrey Pennington, Richard Socher and Christopher D. Manning, Stanford NLP.
  "GloVe: Global Vectors for Word Representation", EMNLP 2014.
  https://nlp.stanford.edu/projects/glove/
- Licence of the vectors: Public Domain Dedication and License (PDDL) 1.0,
  https://opendatacommons.org/licenses/pddl/1-0/
- File used: `glove-wiki-gigaword-100.gz` from the releases of
  https://github.com/RaRe-Technologies/gensim-data
  (md5 `40ec481866001177b8cd4cb0df92924f`, as listed in that project's `list.json`;
  sha256 `4934d4708bf3d65f28fc984dbbfa18af9cbd2505d166a7258a1a957808559b43`).

Changes made by `tools/make_vectors.py`: only the 50,000 most frequent lower-case words made
of letters are kept; the average and the five strongest shared directions are removed; each
vector is rounded to whole numbers from -31 to 31; the result is compressed with zstd.
