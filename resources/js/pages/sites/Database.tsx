import { Link } from '@inertiajs/react';
import { Search } from 'lucide-react';
import { type PointerEvent, useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { AppLayout } from '@/components/layouts';
import { SectionHeader, Text, TextLink } from '@/components/typography';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { formatBytes } from '@/lib/bytes';
import { cn } from '@/lib/utils';

type Column = { name: string; type: string; nullable: boolean; primary: boolean };
type ForeignKey = { columns: string[]; foreign_table: string; foreign_columns: string[] };
type Table = { name: string; columns: Column[]; foreign_keys: ForeignKey[] };

type Props = {
    site: { name: string };
    database: { name: string; owner: string; size: number | null; connections: number } | null;
    tables: Table[] | null;
};

function summary(database: Props['database']): string {
    if (database === null) {
        return 'not found in Postgres';
    }

    return [
        database.size === null ? 'size hidden until sudo cwh3-update runs' : formatBytes(database.size),
        database.connections === 1 ? '1 connection' : `${database.connections} connections`,
        `owned by ${database.owner}`,
    ].join(' · ');
}

/** A name as a Mermaid id, which allows only letters, digits and _. */
function entityId(name: string): string {
    return name.replace(/[^A-Za-z0-9_]/g, '_');
}

/** The tables as a Mermaid entity relationship diagram. */
function toMermaid(tables: Table[]): string {
    const lines = ['erDiagram'];
    for (const table of tables) {
        lines.push(`    ${entityId(table.name)} {`);
        for (const column of table.columns) {
            const foreign = table.foreign_keys.some((key) => key.columns.includes(column.name));
            const keys = [column.primary ? 'PK' : null, foreign ? 'FK' : null].filter(Boolean);
            lines.push(
                `        ${entityId(column.type)} ${entityId(column.name)}${keys.length ? ` ${keys.join(', ')}` : ''}`,
            );
        }
        lines.push('    }');
    }
    for (const table of tables) {
        for (const key of table.foreign_keys) {
            lines.push(
                `    ${entityId(key.foreign_table)} ||--o{ ${entityId(table.name)} : "${key.columns.join(', ')}"`,
            );
        }
    }

    return lines.join('\n');
}

/** Mermaid is large, so it is only loaded when the diagram is first shown. */
async function drawMermaid(element: HTMLElement, definition: string): Promise<SVGSVGElement | null> {
    const { default: mermaid } = await import('mermaid');
    mermaid.initialize({
        startOnLoad: false,
        securityLevel: 'strict',
        theme: document.documentElement.classList.contains('dark') ? 'dark' : 'default',
        // Drawn at full size; the page zooms it instead of shrinking it to fit.
        er: { useMaxWidth: false, fontSize: 16 },
    });
    const { svg } = await mermaid.render(`mermaid-${crypto.randomUUID()}`, definition);
    element.innerHTML = svg;

    return element.querySelector('svg');
}

function entities(svg: SVGSVGElement | null): SVGGElement[] {
    return [...(svg?.querySelectorAll<SVGGElement>('g[id*="-entity-"]') ?? [])];
}

function entityName(entity: Element): string | undefined {
    return entity.id.match(/-entity-(.+)-\d+$/)?.[1];
}

function TableList({
    tables,
    selected,
    onSelect,
}: {
    tables: Table[];
    selected: string | null;
    onSelect: (name: string) => void;
}) {
    const [search, setSearch] = useState('');
    const matching = tables.filter((table) => table.name.toLowerCase().includes(search.toLowerCase()));

    return (
        <div className="space-y-2">
            <div className="relative">
                <Search className="absolute top-2.5 left-2.5 size-4 text-zinc-400" />
                <Input
                    value={search}
                    onChange={(event) => setSearch(event.target.value)}
                    placeholder="Find a table"
                    className="h-9 ps-8"
                />
            </div>
            <ul className="max-h-[70vh] overflow-y-auto rounded-xl border border-zinc-200 p-1 dark:border-zinc-700">
                {matching.map((table) => (
                    <li key={table.name}>
                        <button
                            type="button"
                            onClick={() => onSelect(table.name)}
                            className={cn(
                                'flex w-full items-center justify-between gap-2 rounded-lg px-3 py-1.5 text-start text-sm',
                                table.name === selected
                                    ? 'bg-zinc-100 font-medium text-zinc-900 dark:bg-zinc-700 dark:text-white'
                                    : 'text-zinc-600 hover:bg-zinc-50 dark:text-zinc-300 dark:hover:bg-zinc-700/50',
                            )}
                        >
                            <span className="truncate font-mono">{table.name}</span>
                            <span className="text-xs text-zinc-400">{table.columns.length}</span>
                        </button>
                    </li>
                ))}
                {matching.length === 0 && <li className="px-3 py-1.5 text-sm text-zinc-500">No tables match.</li>}
            </ul>
        </div>
    );
}

function TableDetails({
    tables,
    table,
    onSelect,
}: {
    tables: Table[];
    table: Table;
    onSelect: (name: string) => void;
}) {
    const foreignKeyFor = (column: string) => table.foreign_keys.find((key) => key.columns.includes(column));
    const referencedBy = tables.flatMap((other) =>
        other.foreign_keys
            .filter((key) => key.foreign_table === table.name)
            .map((key) => ({ table: other.name, columns: key.columns })),
    );

    return (
        <div className="min-w-0 space-y-4">
            <h3 className="font-mono text-base font-medium text-zinc-800 dark:text-white">{table.name}</h3>
            <div className="overflow-x-auto rounded-xl border border-zinc-200 dark:border-zinc-700">
                <table className="w-full text-sm">
                    <thead className="bg-zinc-50 text-zinc-500 dark:bg-zinc-900 dark:text-zinc-400">
                        <tr>
                            <th className="px-3 py-2 text-start font-medium">Column</th>
                            <th className="px-3 py-2 text-start font-medium">Type</th>
                            <th className="px-3 py-2 text-start font-medium">Null</th>
                            <th className="px-3 py-2 text-start font-medium">Key</th>
                        </tr>
                    </thead>
                    <tbody className="divide-y divide-zinc-200 dark:divide-zinc-700">
                        {table.columns.map((column) => {
                            const key = foreignKeyFor(column.name);

                            return (
                                <tr key={column.name}>
                                    <td className="px-3 py-2 font-mono">{column.name}</td>
                                    <td className="px-3 py-2 font-mono text-zinc-500 dark:text-zinc-400">
                                        {column.type}
                                    </td>
                                    <td className="px-3 py-2 text-zinc-500 dark:text-zinc-400">
                                        {column.nullable ? 'yes' : ''}
                                    </td>
                                    <td className="px-3 py-2">
                                        {column.primary && (
                                            <span className="me-1 rounded bg-amber-100 px-1.5 py-0.5 text-xs font-medium text-amber-800 dark:bg-amber-400/20 dark:text-amber-300">
                                                PK
                                            </span>
                                        )}
                                        {key && (
                                            <button
                                                type="button"
                                                onClick={() => onSelect(key.foreign_table)}
                                                className="rounded bg-sky-100 px-1.5 py-0.5 font-mono text-xs text-sky-800 hover:underline dark:bg-sky-400/20 dark:text-sky-300"
                                            >
                                                → {key.foreign_table}.{key.foreign_columns.join(', ')}
                                            </button>
                                        )}
                                    </td>
                                </tr>
                            );
                        })}
                    </tbody>
                </table>
            </div>
            {referencedBy.length > 0 && (
                <div className="space-y-1">
                    <Text>Referenced by</Text>
                    <div className="flex flex-wrap gap-2">
                        {referencedBy.map((reference) => (
                            <button
                                key={reference.table + reference.columns.join()}
                                type="button"
                                onClick={() => onSelect(reference.table)}
                                className="rounded bg-zinc-100 px-2 py-1 font-mono text-xs hover:underline dark:bg-zinc-700"
                            >
                                {reference.table}.{reference.columns.join(', ')}
                            </button>
                        ))}
                    </div>
                </div>
            )}
        </div>
    );
}

/** The diagram, drawn at its real size and zoomed by resizing the SVG, so the browser scrolls it. */
function Diagram({
    tables,
    selected,
    onSelect,
}: {
    tables: Table[];
    selected: string | null;
    onSelect: (name: string) => void;
}) {
    const viewport = useRef<HTMLDivElement>(null);
    const canvas = useRef<HTMLDivElement>(null);
    const svg = useRef<SVGSVGElement | null>(null);
    const size = useRef({ width: 0, height: 0 });
    const scale = useRef(1);
    const drag = useRef<{ x: number; y: number; left: number; top: number; moved: boolean } | null>(null);
    const [shownScale, setShownScale] = useState(1);
    const [dragging, setDragging] = useState(false);
    const [failed, setFailed] = useState(false);
    const definition = useMemo(() => toMermaid(tables), [tables]);

    /** Resizes the diagram to `to`, keeping the point (x, y) of the viewport still. */
    const apply = useCallback((to: number, x?: number, y?: number) => {
        const frame = viewport.current;
        scale.current = to;
        setShownScale(to);
        if (!svg.current || !frame) {
            return;
        }
        const pointX = x ?? frame.clientWidth / 2;
        const pointY = y ?? frame.clientHeight / 2;
        const before = parseFloat(svg.current.style.width) || size.current.width * to;
        const ratio = (size.current.width * to) / before;
        const left = (frame.scrollLeft + pointX) * ratio - pointX;
        const top = (frame.scrollTop + pointY) * ratio - pointY;
        for (const [name, value] of [
            ['width', size.current.width * to],
            ['height', size.current.height * to],
        ] as const) {
            svg.current.setAttribute(name, String(value));
            svg.current.style[name] = `${value}px`;
        }
        svg.current.style.maxWidth = 'none';
        frame.scrollTo(left, top);
    }, []);

    const zoom = useCallback(
        (by: number, x?: number, y?: number) => apply(Math.min(4, Math.max(0.1, scale.current * by)), x, y),
        [apply],
    );

    const fit = useCallback(() => {
        const width = viewport.current?.clientWidth ?? 0;
        apply(Math.min(1, Math.max(0.1, (width - 32) / (size.current.width || 1))), 0, 0);
    }, [apply]);

    const picked = useRef(selected);
    picked.current = selected;

    const highlight = useCallback(() => {
        const all = entities(svg.current);
        const name = picked.current;
        const chosen = all.find((entity) => name !== null && entityName(entity) === entityId(name));
        all.forEach((entity) => {
            entity.style.filter = entity === chosen ? 'drop-shadow(0 0 6px rgb(14 165 233 / 0.9))' : '';
            entity.style.opacity = chosen && entity !== chosen ? '0.55' : '';
        });

        return chosen;
    }, []);

    useEffect(() => {
        let cancelled = false;
        if (!canvas.current) {
            return;
        }
        drawMermaid(canvas.current, definition)
            .then((drawn) => {
                if (cancelled || !drawn) {
                    return;
                }
                svg.current = drawn;
                const box = drawn.viewBox?.baseVal;
                const rect = drawn.getBoundingClientRect();
                size.current = { width: box?.width || rect.width, height: box?.height || rect.height };
                // Mermaid sets a max-width; the size is set here instead.
                drawn.removeAttribute('style');
                entities(drawn).forEach((entity) => (entity.style.cursor = 'pointer'));
                fit();
                highlight();
            })
            .catch(() => !cancelled && setFailed(true));

        return () => {
            cancelled = true;
        };
    }, [definition, fit, highlight]);

    // Highlights the picked table and scrolls the diagram so it's in view.
    useEffect(() => {
        const chosen = highlight();
        const frame = viewport.current;
        if (!chosen || !frame) {
            return;
        }
        const box = chosen.getBoundingClientRect();
        const view = frame.getBoundingClientRect();
        if (box.left < view.left || box.right > view.right || box.top < view.top || box.bottom > view.bottom) {
            frame.scrollBy({
                left: box.left + box.width / 2 - (view.left + view.width / 2),
                top: box.top + box.height / 2 - (view.top + view.height / 2),
                behavior: 'smooth',
            });
        }
    }, [selected, highlight]);

    // The wheel zooms around the pointer. React's onWheel can't stop the page scrolling, so it's added here.
    useEffect(() => {
        const frame = viewport.current;
        if (!frame) {
            return;
        }
        const wheel = (event: WheelEvent) => {
            event.preventDefault();
            const view = frame.getBoundingClientRect();
            // deltaMode 1 is lines (Firefox); pixels otherwise. Small steps from trackpads zoom gently.
            const delta = event.deltaY * (event.deltaMode === 1 ? 33 : 1);
            zoom(
                Math.exp(-Math.max(-300, Math.min(300, delta)) * 0.002),
                event.clientX - view.left,
                event.clientY - view.top,
            );
        };
        frame.addEventListener('wheel', wheel, { passive: false });

        return () => frame.removeEventListener('wheel', wheel);
    }, [zoom]);

    const grab = (event: PointerEvent<HTMLDivElement>) => {
        const frame = event.currentTarget;
        drag.current = {
            x: event.clientX,
            y: event.clientY,
            left: frame.scrollLeft,
            top: frame.scrollTop,
            moved: false,
        };
    };

    const pan = (event: PointerEvent<HTMLDivElement>) => {
        if (!drag.current) {
            return;
        }
        const dx = event.clientX - drag.current.x;
        const dy = event.clientY - drag.current.y;
        if (!drag.current.moved && Math.abs(dx) + Math.abs(dy) > 4) {
            drag.current.moved = true;
            setDragging(true);
        }
        event.currentTarget.scrollTo(drag.current.left - dx, drag.current.top - dy);
    };

    // A press that didn't move is a click, which picks the table under it.
    useEffect(() => {
        const release = (event: globalThis.PointerEvent) => {
            const target = event.target instanceof Element ? event.target : null;
            if (drag.current && !drag.current.moved && target && viewport.current?.contains(target)) {
                const entity = target.closest('g[id*="-entity-"]');
                const id = entity ? entityName(entity) : undefined;
                const table = tables.find((candidate) => entityId(candidate.name) === id);
                if (table) {
                    onSelect(table.name);
                }
            }
            drag.current = null;
            setDragging(false);
        };
        window.addEventListener('pointerup', release);

        return () => window.removeEventListener('pointerup', release);
    }, [tables, onSelect]);

    return (
        <div className="min-w-0 space-y-2">
            <div className="flex flex-wrap items-center gap-2">
                <Button variant="outline" size="sm" onClick={() => zoom(1 / 1.25)} aria-label="Zoom out">
                    −
                </Button>
                <Button variant="outline" size="sm" onClick={() => zoom(1.25)} aria-label="Zoom in">
                    +
                </Button>
                <Button variant="outline" size="sm" onClick={fit}>
                    Fit
                </Button>
                <Button variant="outline" size="sm" onClick={() => apply(1)}>
                    100%
                </Button>
                <Text className="w-12 text-xs tabular-nums">{Math.round(shownScale * 100)}%</Text>
                <Text className="text-xs">Scroll to zoom, drag to move around, click a table to highlight it.</Text>
            </div>
            <div
                ref={viewport}
                onPointerDown={grab}
                onPointerMove={pan}
                className={cn(
                    'h-[75vh] overflow-auto rounded-xl border border-zinc-200 p-4 dark:border-zinc-700',
                    dragging ? 'cursor-grabbing select-none' : 'cursor-grab',
                )}
            >
                <div ref={canvas}>
                    <Text>{failed ? "The diagram couldn't be drawn." : 'Drawing…'}</Text>
                </div>
            </div>
        </div>
    );
}

/** The tables (a list beside the picked table's columns) or the diagram. A table picked in one is picked in both. */
function Schema({ tables }: { tables: Table[] | null }) {
    const [view, setView] = useState<'tables' | 'diagram'>('tables');
    const [diagramShown, setDiagramShown] = useState(false);
    const [selected, setSelected] = useState<string | null>(tables?.[0]?.name ?? null);
    const table = tables?.find((candidate) => candidate.name === selected);

    const show = (next: 'tables' | 'diagram') => {
        setView(next);
        if (next === 'diagram') {
            setDiagramShown(true);
        }
    };

    return (
        <div className="space-y-3">
            <SectionHeader title="Schema">
                {tables !== null && tables.length > 0 && (
                    <Text>{tables.length === 1 ? '1 table' : `${tables.length} tables`}</Text>
                )}
            </SectionHeader>
            {tables === null ? (
                <Text>Couldn't read the tables from the Shared Server.</Text>
            ) : tables.length === 0 ? (
                <Text>The database has no tables yet. They appear after a Deployment runs its migrations.</Text>
            ) : (
                <div className="space-y-3">
                    <div className="inline-flex rounded-lg border border-zinc-200 p-0.5 dark:border-zinc-700">
                        {(['tables', 'diagram'] as const).map((option) => (
                            <button
                                key={option}
                                type="button"
                                aria-pressed={view === option}
                                onClick={() => show(option)}
                                className={cn(
                                    'rounded-md px-3 py-1 text-sm',
                                    view === option
                                        ? 'bg-zinc-100 font-medium text-zinc-900 dark:bg-zinc-700 dark:text-white'
                                        : 'text-zinc-500 hover:text-zinc-800 dark:text-zinc-400 dark:hover:text-white',
                                )}
                            >
                                {option === 'tables' ? 'Tables' : 'Diagram'}
                            </button>
                        ))}
                    </div>
                    <div
                        className={cn(
                            'grid grid-cols-[minmax(9rem,14rem)_minmax(0,1fr)] content-start gap-4',
                            view !== 'tables' && 'hidden',
                        )}
                    >
                        <TableList tables={tables} selected={selected} onSelect={setSelected} />
                        {table && <TableDetails tables={tables} table={table} onSelect={setSelected} />}
                    </div>
                    {diagramShown && (
                        <div className={cn(view !== 'diagram' && 'hidden')}>
                            <Diagram tables={tables} selected={selected} onSelect={setSelected} />
                        </div>
                    )}
                </div>
            )}
        </div>
    );
}

export default function Database({ site, database, tables }: Props) {
    return (
        <AppLayout
            title="Database"
            description={
                <>
                    <span className="mb-1 flex gap-2">
                        <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                        <span className="text-zinc-400">/</span>
                        <TextLink href="/server/postgres">All databases</TextLink>
                    </span>
                    <span className="font-mono">{site.name}</span>
                    {` · ${summary(database)}`}
                </>
            }
            actions={
                // The Console's own rows hold its sign-ins, so they aren't shown.
                site.name !== 'console' && (
                    <Button asChild variant="outline">
                        <Link href={`/sites/${site.name}/database/data`}>Browse data and run SQL</Link>
                    </Button>
                )
            }
        >
            <Schema tables={tables} />
        </AppLayout>
    );
}
