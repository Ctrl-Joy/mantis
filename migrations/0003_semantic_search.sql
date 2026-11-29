-- Semantic code retrieval (pgvector). `embedding_model` tags the vector space a
-- row's embedding belongs to; rows embedded by another model (or not yet
-- embedded) are re-embedded by the indexer and never compared across models.
ALTER TABLE code_chunks ADD COLUMN embedding_model TEXT;

-- Approximate nearest-neighbour search by cosine distance.
CREATE INDEX code_chunks_embedding_hnsw ON code_chunks USING hnsw (embedding vector_cosine_ops);
-- Fast lookup of chunks that still need an embedding.
CREATE INDEX code_chunks_embedding_pending ON code_chunks (repo_id) WHERE embedding IS NULL;
