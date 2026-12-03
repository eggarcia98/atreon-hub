// Minimal hash router: #/tasks, #/tasks/12, #/runs/<id>, #/repositories, #/agents.

function current(): string {
  return location.hash.replace(/^#/, '') || '/tasks';
}

export const route = $state({ path: current() });

window.addEventListener('hashchange', () => {
  route.path = current();
});

export function go(path: string): void {
  location.hash = path;
}
