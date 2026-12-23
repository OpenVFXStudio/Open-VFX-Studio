// @ts-nocheck From our website's first screen (lib/film/turn.ts, checked and tested there with three's types, which OVS does not carry).
/** The page has its turn (a touch, a frame); then it goes on, ahead of what else waits. */
export const turn = (): Promise<void> => {
  const { scheduler } = globalThis as { scheduler?: { yield?: () => Promise<void> } };
  if (scheduler?.yield) return scheduler.yield();
  return new Promise((go) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => (port1.close(), go());
    port2.postMessage(0);
  });
};
