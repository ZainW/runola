// The part of the Workers runtime this site uses. The binding is declared in wrangler.jsonc.
declare module 'cloudflare:workers' {
  interface R2ObjectBody {
    body: ReadableStream
    size: number
    httpEtag: string
    json<T>(): Promise<T>
  }
  interface R2Bucket {
    get(key: string): Promise<R2ObjectBody | null>
  }
  export const env: { RELEASES: R2Bucket }
}
