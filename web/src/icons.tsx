// Inline SVG icons for buttons: glyphs (+, ✕, arrows) and the canvas tools.

export type IconName = 'plus' | 'x' | 'download' | 'check' | 'chevron-up' | 'chevron-down' | 'chevron-left' | 'chevron-right' | 'copy' | 'cut' | 'paste' | 'trash' | 'rotate' | 'flip';

const line = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.5, strokeLinecap: 'round', strokeLinejoin: 'round' } as const;

export function Icon({ name, className = 'btn-icon' }: { name: IconName; className?: string }) {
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
      {name === 'chevron-left' && <path d="M10 4l-4 4 4 4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />}
      {name === 'chevron-right' && <path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />}
      {name === 'copy' && <path d="M5.5 5.5h7v7.5h-7zM3 10.5V3h6.5" {...line} />}
      {name === 'cut' && <path d="M5.5 10.2 12 2.5M10.5 10.2 4 2.5M3 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0M9 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0" {...line} />}
      {name === 'paste' && <path d="M5.5 3H3.5v11h9V3h-2M5.5 2h5v2.5h-5zM6 8.5h4M6 11h4" {...line} />}
      {name === 'trash' && <path d="M2.5 4h11M6 4V2.5h4V4M4 4l.7 9.5h6.6L12 4M6.8 6.5v5M9.2 6.5v5" {...line} />}
      {name === 'rotate' && <path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v3h-3" {...line} />}
      {name === 'flip' && <path d="M8 1.5v13M6 4 2 12h4zM10 4l4 8h-4z" {...line} />}
    </svg>
  );
}
