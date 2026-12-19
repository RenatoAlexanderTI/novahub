/** Marca de NOVA: una estrella de cuatro puntas con un rayo encendido en el color de acento. */
export function NovaMark({ className = "" }: { className?: string }) {
  return (
    <svg className={`mark ${className}`} viewBox="0 0 32 32" aria-hidden>
      <path className="mark__star" d="M16 1.5C16.9 10.9 21.1 15.1 30.5 16C21.1 16.9 16.9 21.1 16 30.5C15.1 21.1 10.9 16.9 1.5 16C10.9 15.1 15.1 10.9 16 1.5Z" />
      <path className="mark__ray" d="M20.6 11.4L29.2 2.8" />
    </svg>
  );
}
