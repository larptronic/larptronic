// Inline SVG icons for buttons that used to show a text glyph (+, ✕, down arrow).

export function Icon({ name, className = 'btn-icon' }: { name: 'plus' | 'x' | 'download' | 'check' | 'chevron-up' | 'chevron-down'; className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" aria-hidden="true">
      {name === 'plus' && <path d="M8 3v10M3 8h10" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />}
      {name === 'x' && <path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />}
      {name === 'download' && (
        <path d="M8 2.5v8M4.8 7.5 8 10.7l3.2-3.2M3 13h10" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
      )}
      {name === 'check' && <path d="M3.5 8.5 6.5 11.5 12.5 4.5" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" />}
      {name === 'chevron-up' && <path d="M4 10l4-4 4 4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />}
      {name === 'chevron-down' && <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />}
    </svg>
  );
}
