// The Worker's bindings, which the oracle's driver fills in for each history.
export const env: { RELEASES: { get: (key: string) => Promise<unknown> } } = {
  RELEASES: { get: () => Promise.reject(new Error('no bucket installed for this history')) },
}
