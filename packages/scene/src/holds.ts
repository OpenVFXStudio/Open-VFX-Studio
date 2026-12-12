// The hold registry (no React): a frame does not settle while a hold is active.
const active = new Map<number, string>()
let nextId = 1
let waiters: Array<() => void> = []

/** Take a hold; seek() will not resolve until the returned release is called. Idempotent release. */
export function acquireHold(label: string): () => void {
  const id = nextId++
  active.set(id, label)
  return () => {
    if (!active.delete(id)) return
    if (active.size === 0) {
      const w = waiters
      waiters = []
      w.forEach((fn) => fn())
    }
  }
}

export function activeHolds(): string[] {
  return [...active.values()]
}

/** Resolves when no holds are active; rejects (naming the held labels) after timeoutMs. */
/** `timers`: the real clock (an HTML scene's page globals run on scene time, which stands still while settling). */
export function holdsIdle(
  timeoutMs = 30000,
  timers: { setTimeout: (fn: () => void, ms: number) => unknown; clearTimeout: (id: never) => void } = globalThis as never,
): Promise<void> {
  if (active.size === 0) return Promise.resolve()
  return new Promise((resolve, reject) => {
    const done = () => {
      timers.clearTimeout(timer as never)
      resolve()
    }
    const timer = timers.setTimeout(() => {
      waiters = waiters.filter((w) => w !== done)
      reject(new Error(`seek timed out after ${timeoutMs}ms waiting for holds: ${activeHolds().join(', ')}`))
    }, timeoutMs)
    waiters.push(done)
  })
}
