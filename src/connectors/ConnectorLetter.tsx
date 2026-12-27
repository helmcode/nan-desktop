// The first-letter badge that stands for a connector (no favicon is
// fetched from the renderer).

export function ConnectorLetter({ name }: { name: string }) {
  return (
    <span className="connector-letter" aria-hidden="true">
      {name.slice(0, 1).toUpperCase()}
    </span>
  );
}
