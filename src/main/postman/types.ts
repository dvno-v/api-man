/** The subset of Postman Collection v2.x we read and write. */

export interface PmInfo {
  name?: string
  description?: string | { content?: string }
  schema?: string
  _postman_id?: string
}

export interface PmKeyValue {
  key?: string
  value?: string
  /** Collections mark a row off with `disabled`; environments use `enabled`. */
  disabled?: boolean
  enabled?: boolean
  type?: string
  description?: string
}

export interface PmUrl {
  raw?: string
  protocol?: string
  host?: string[] | string
  path?: string[] | string
  port?: string
  query?: PmKeyValue[]
  variable?: PmKeyValue[]
}

export interface PmBody {
  mode?: 'raw' | 'formdata' | 'urlencoded' | 'file' | 'graphql'
  raw?: string
  formdata?: PmKeyValue[]
  urlencoded?: PmKeyValue[]
  graphql?: { query?: string; variables?: string }
  options?: { raw?: { language?: string } }
}

export interface PmAuth {
  type?: string
  bearer?: PmKeyValue[]
  basic?: PmKeyValue[]
  apikey?: PmKeyValue[]
  [key: string]: unknown
}

export interface PmRequest {
  method?: string
  header?: PmKeyValue[] | string
  url?: PmUrl | string
  body?: PmBody
  auth?: PmAuth
  description?: string | { content?: string }
}

export interface PmScript {
  exec?: string[] | string
  type?: string
}

export interface PmEvent {
  listen?: 'prerequest' | 'test'
  script?: PmScript
}

export interface PmItem {
  name?: string
  item?: PmItem[]
  request?: PmRequest | string
  event?: PmEvent[]
  description?: string | { content?: string }
  auth?: PmAuth
}

export interface PmCollection {
  info?: PmInfo
  item?: PmItem[]
  variable?: PmKeyValue[]
  auth?: PmAuth
  event?: PmEvent[]
}

export interface PmEnvironment {
  id?: string
  name?: string
  values?: PmKeyValue[]
  _postman_variable_scope?: string
}
