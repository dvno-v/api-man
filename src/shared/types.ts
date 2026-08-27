/** Core data model. Shared verbatim between the Electron main process and the UI. */

export type HttpMethod =
  | 'GET'
  | 'POST'
  | 'PUT'
  | 'PATCH'
  | 'DELETE'
  | 'HEAD'
  | 'OPTIONS'

export const HTTP_METHODS: HttpMethod[] = [
  'GET',
  'POST',
  'PUT',
  'PATCH',
  'DELETE',
  'HEAD',
  'OPTIONS'
]

/** A header, query param, or form field. `enabled: false` keeps a row around without sending it. */
export interface KeyValue {
  name: string
  value: string
  enabled: boolean
  /** Marks a value that must never be written to a committed file or shown unmasked. */
  secret?: boolean
}

export type AuthType = 'none' | 'inherit' | 'bearer' | 'basic' | 'apikey'

export interface Auth {
  type: AuthType
  token?: string
  username?: string
  password?: string
  /** apikey only */
  key?: string
  value?: string
  placement?: 'header' | 'query'
}

export type BodyType = 'none' | 'json' | 'text' | 'xml' | 'form' | 'urlencoded'

export interface Body {
  type: BodyType
  /** Used by json / text / xml. */
  text?: string
  /** Used by form / urlencoded. */
  fields?: KeyValue[]
}

export interface Scripts {
  pre?: string
  post?: string
}

export interface RequestNode {
  kind: 'request'
  /** Stable id derived from the file path. */
  id: string
  name: string
  /** Absolute path of the .yaml file backing this request. */
  filePath: string
  method: HttpMethod
  url: string
  params: KeyValue[]
  headers: KeyValue[]
  body: Body
  auth: Auth
  scripts: Scripts
  /** One expression per line, evaluated after the response arrives. */
  asserts: string[]
  /** Sort order within its folder. */
  seq: number
  docs?: string
}

export interface FolderNode {
  kind: 'folder'
  id: string
  name: string
  /** Absolute path of the directory backing this folder. */
  dirPath: string
  children: TreeNode[]
  seq: number
}

export type TreeNode = RequestNode | FolderNode

export interface Collection {
  id: string
  name: string
  /** Absolute path of the collection root directory. */
  rootDir: string
  children: TreeNode[]
  /** Applied to every request in the collection unless overridden. */
  headers: KeyValue[]
  auth: Auth
  /** Collection-wide variables; an environment overrides these by name. */
  variables: KeyValue[]
  scripts: Scripts
}

export interface Environment {
  name: string
  filePath: string
  values: KeyValue[]
  /** True when the file is gitignored (`*.local.yaml`) and may hold secrets. */
  local: boolean
}

export interface ResponseTiming {
  /** Wall-clock milliseconds from send to last byte. */
  totalMs: number
  /** Milliseconds until the response headers arrived. */
  firstByteMs: number
}

export interface HttpResponse {
  status: number
  statusText: string
  headers: Record<string, string>
  /** Decoded as UTF-8 text. Binary payloads are base64 with `bodyIsBase64` set. */
  body: string
  bodyIsBase64: boolean
  bodySize: number
  timing: ResponseTiming
  /** Each hop the client followed, in order. */
  redirects: string[]
}

export interface TestResult {
  name: string
  passed: boolean
  error?: string
}

export interface ConsoleLine {
  level: 'log' | 'warn' | 'error'
  text: string
}

/** What actually went on the wire, after interpolation and auth. */
export interface SentRequest {
  method: string
  url: string
  headers: Record<string, string>
  body?: string
}

export interface ExecResult {
  requestId: string
  sent?: SentRequest
  response?: HttpResponse
  tests: TestResult[]
  console: ConsoleLine[]
  /** Set when the request could not complete at all (DNS, TLS, timeout, script throw). */
  error?: string
}

/** Variable scopes, lowest to highest precedence. */
export interface VariableScopes {
  collection: Record<string, string>
  environment: Record<string, string>
  /** Set at runtime by scripts; survives for the life of the app session. */
  runtime: Record<string, string>
}

export interface RequestSettings {
  timeoutMs: number
  followRedirects: boolean
  maxRedirects: number
  /** Off by default; needed for self-signed certs in dev environments. */
  validateTls: boolean
}

export const DEFAULT_SETTINGS: RequestSettings = {
  timeoutMs: 30_000,
  followRedirects: true,
  maxRedirects: 10,
  validateTls: true
}
