// Runs at the end of each previewed page. Pages without an origin start at the top when
// they load again. So this tells the viewer what is scrolled where, and goes there again.
(() => {
  document.currentScript.remove();
  if (parent === self) return;
  const root = document.documentElement;
  const quiet = { capture: true, passive: true };
  const say = (message) => parent.postMessage(message, "*");
  // The place of an element in the page. Empty for the page itself.
  const nameOf = (element) => {
    const path = [];
    for (let e = element; e && e !== root; e = e.parentElement) {
      path.unshift(e.parentElement ? [...e.parentElement.children].indexOf(e) : -1);
    }
    return path.join("/");
  };
  const find = (name) =>
    name ? name.split("/").reduce((e, i) => e && e.children[i], root) : document.scrollingElement;
  const at = {};
  let wanted = {};
  let timer = 0;
  const go = () => {
    for (const name in wanted) {
      const [left, top] = wanted[name];
      find(name)?.scrollTo({ left, top, behavior: "instant" });
    }
  };
  addEventListener("scroll", ({ target }) => {
    const name = target === document ? "" : nameOf(target);
    const element = name ? target : document.scrollingElement;
    if (!element) return;
    at[name] = [element.scrollLeft, element.scrollTop];
    timer ||= setTimeout(() => {
      timer = 0;
      say({ tabmux: "at", at });
    }, 100);
  }, quiet);
  addEventListener("message", ({ source, data }) => {
    if (source !== parent || data?.tabmux !== "go") return;
    wanted = data.at;
    go();
  });
  // Images make the page longer. But the user may have moved on by then.
  for (const type of ["wheel", "touchstart", "mousedown", "keydown"]) {
    addEventListener(type, () => (wanted = {}), quiet);
  }
  addEventListener("load", go);
  say({ tabmux: "ready" });
})();
