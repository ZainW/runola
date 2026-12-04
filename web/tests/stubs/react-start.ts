// A server function, called in the same process: the oracle checks what its handler returns,
// not Start's transport.
export const createServerFn = () => ({ handler: <T>(fn: () => T) => fn })
