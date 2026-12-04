export function byId<T extends HTMLElement>(id: string, type: { new (): T }): T {
  const el = document.getElementById(id);
  if (!(el instanceof type)) throw new Error(`#${id} is not a ${type.name}`);
  return el;
}

export function data(el: HTMLElement | SVGElement, key: string): string {
  const value = el.dataset[key];
  if (value === undefined) throw new Error(`<${el.tagName}> has no data-${key}`);
  return value;
}
