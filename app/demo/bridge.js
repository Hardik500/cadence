// Demo stand-in for src/lib/bridge.js: the stage page pushes states in and
// hears about clicks on the window's controls.
let listener = null;
let last = null;

window.cadence = {
  push(state) {
    last = state;
    listener?.(state);
  },
};

export async function invoke(cmd, args) {
  return window.parent?.stage?.onInvoke(cmd, args);
}

export async function onState(cb) {
  listener = cb;
  if (last) cb(last);
  return () => (listener = null);
}

export async function windowAction() {}

export const isPreview = false;
