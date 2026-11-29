/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** Optional backend origin for split deployments; empty = same origin (recommended). */
  readonly VITE_API_BASE_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
