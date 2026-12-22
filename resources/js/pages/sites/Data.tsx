import { ArrowDown, ArrowUp, ArrowUpDown, Search, X } from 'lucide-react';
import { type ReactNode, useCallback, useEffect, useState } from 'react';

import { Callout } from '@/components/callout';
import { AppLayout } from '@/components/layouts';
import { SectionHeader, Text, TextLink } from '@/components/typography';
import {
    AlertDialog,
    AlertDialogAction,
    AlertDialogCancel,
    AlertDialogContent,
    AlertDialogDescription,
    AlertDialogFooter,
    AlertDialogHeader,
    AlertDialogTitle,
    AlertDialogTrigger,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Sheet, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle } from '@/components/ui/sheet';
import { Textarea } from '@/components/ui/textarea';
import { cn } from '@/lib/utils';
import { xsrfToken } from '@/lib/xsrf';

type Column = { name: string; type: string; nullable: boolean; primary: boolean };
type Table = { name: string; columns: Column[] };

type Props = {
    site: { name: string };
    tables: Table[] | null;
};

type Value = string | null;

/** How the Browser orders a table's rows. Null keeps the default primary key order. */
type Sort = { column: string; direction: 'asc' | 'desc' } | null;

/** Types Postgres has no ordering for, so sorting by them would fail. Arrays' type names start with _. */
const UNSORTABLE_TYPE = /^_?(json|xml|point|line|lseg|box|path|polygon|circle)$/;

/** The next sort when a column's header is clicked: default, then ascending, then descending, then default again. */
function nextSort(sort: Sort, column: string): Sort {
    if (sort?.column !== column) {
        return { column, direction: 'asc' };
    }
    return sort.direction === 'asc' ? { column, direction: 'desc' } : null;
}

type Outcome =
    | { kind: 'rows'; columns: string[]; rows: Value[][]; truncated: boolean }
    | { kind: 'done'; message: string }
    | { kind: 'failed'; message: string; changes_data: boolean };

/** source_table names the one table a SELECT's rows came from, as plain columns, so they can be edited. */
type Result = Outcome & { drastic: boolean; backed_up_as: string | null; source_table: string | null };

const PAGE_SIZE = 50;

/** A name as Postgres reads it, quoted. The schema names a table outside public as schema.table. */
function identifier(name: string): string {
    return name
        .split('.')
        .map((part) => `"${part.replaceAll('"', '""')}"`)
        .join('.');
}

/** Text as a Postgres string literal, which Postgres turns into the column's type. */
function literal(value: Value): string {
    return value === null ? 'NULL' : `'${value.replaceAll("'", "''")}'`;
}

/** Runs one statement on the Site's database. Only reads unless `change` is set. */
async function runQuery(site: string, body: { sql: string; change?: boolean; confirm?: string }): Promise<Result> {
    const failed = (message: string): Result => ({
        kind: 'failed',
        message,
        changes_data: false,
        drastic: false,
        backed_up_as: null,
        source_table: null,
    });
    let response: Response;
    try {
        response = await fetch(`/sites/${site}/database/queries`, {
            method: 'POST',
            headers: {
                accept: 'application/json',
                'content-type': 'application/json',
                'X-XSRF-TOKEN': xsrfToken(),
            },
            body: JSON.stringify(body),
        });
    } catch {
        return failed("The Console couldn't be reached. Check your connection and try again.");
    }
    // The password check ran out, so the request was sent to the page that asks for it.
    if (response.redirected || !response.headers.get('content-type')?.includes('application/json')) {
        return failed('Your password needs confirming again. Reload this page to confirm it, then run this again.');
    }
    const answer = await response.json();
    if (response.status === 422) {
        const errors = Object.values(answer.errors ?? {}).flat() as string[];
        return failed(errors.join(' ') || answer.message);
    }
    if (!response.ok) {
        return failed(`The Console couldn't run it (HTTP ${response.status}).`);
    }

    return answer as Result;
}

function NullValue() {
    return <span className="text-xs text-zinc-400 italic">NULL</span>;
}

function Rows({ columns, rows }: { columns: string[]; rows: Value[][] }) {
    return (
        <div className="max-h-[65vh] overflow-auto rounded-xl border border-zinc-200 dark:border-zinc-700">
            <table className="w-full text-sm">
                <thead className="sticky top-0 bg-zinc-50 text-zinc-500 dark:bg-zinc-900 dark:text-zinc-400">
                    <tr>
                        {columns.map((column, index) => (
                            <th key={index} className="px-3 py-2 text-start font-mono font-medium whitespace-nowrap">
                                {column}
                            </th>
                        ))}
                    </tr>
                </thead>
                <tbody className="divide-y divide-zinc-200 dark:divide-zinc-700">
                    {rows.map((row, rowIndex) => (
                        <tr key={rowIndex}>
                            {row.map((value, index) => (
                                <td
                                    key={index}
                                    title={value ?? 'NULL'}
                                    className="max-w-xs truncate px-3 py-1.5 font-mono text-xs"
                                >
                                    {value === null ? <NullValue /> : value}
                                </td>
                            ))}
                        </tr>
                    ))}
                </tbody>
            </table>
        </div>
    );
}

/** What a statement came to: its rows, what psql said, or Postgres's error. */
/**
 * The table a query's rows can be edited in: the one they came from, when it has a primary key and
 * the rows hold all of it and nothing but its columns.
 */
function editableTable(result: Result, tables: Table[] | null): Table | null {
    if (result.kind !== 'rows' || result.source_table === null) {
        return null;
    }
    const table = tables?.find((candidate) => candidate.name === result.source_table);
    const keys = table?.columns.filter((column) => column.primary) ?? [];
    if (
        !table ||
        keys.length === 0 ||
        keys.some((key) => !result.columns.includes(key.name)) ||
        result.columns.some((column) => !table.columns.some((candidate) => candidate.name === column))
    ) {
        return null;
    }

    return table;
}

function ResultView({
    result,
    editing,
}: {
    result: Result;
    /** Lets a query's rows be edited in the table they came from. */
    editing?: { site: string; table: Table | null; onChanged: (message: string) => void };
}) {
    return (
        <div className="space-y-2">
            {result.backed_up_as && (
                <Callout variant="zinc" heading={`Backed up first as ${result.backed_up_as}`}>
                    To undo this, restore that backup on the Backups page.
                </Callout>
            )}
            {result.kind === 'rows' ? (
                <>
                    <Text className="text-xs">
                        {result.rows.length === 1 ? '1 row' : `${result.rows.length} rows`}
                        {result.truncated && ', the first ones only. Add a LIMIT or a WHERE to see others.'}
                    </Text>
                    {result.columns.length > 0 && editing?.table ? (
                        <EditableRows
                            site={editing.site}
                            table={editing.table}
                            columns={result.columns}
                            rows={result.rows}
                            editable
                            onChanged={editing.onChanged}
                        />
                    ) : (
                        result.columns.length > 0 && (
                            <>
                                {editing && result.rows.length > 0 && (
                                    <Text className="text-xs">
                                        To edit rows here, select * or plain column names from one table, and include
                                        its primary key.
                                    </Text>
                                )}
                                <Rows columns={result.columns} rows={result.rows} />
                            </>
                        )
                    )}
                </>
            ) : result.kind === 'done' ? (
                <pre className="overflow-x-auto rounded-xl border border-zinc-200 p-3 font-mono text-xs dark:border-zinc-700">
                    {result.message || 'Done.'}
                </pre>
            ) : (
                <pre className="overflow-x-auto rounded-xl border border-red-400/30 bg-red-50 p-3 font-mono text-xs whitespace-pre-wrap text-red-800 dark:bg-red-400/15 dark:text-red-200">
                    {result.message}
                </pre>
            )}
        </div>
    );
}

/**
 * Asks before a statement changes data. One that drops or empties something also needs the
 * Site's name typed, and the Console backs the database up before it runs.
 */
function ChangeDialog({
    site,
    sql,
    drastic,
    trigger,
    onConfirm,
}: {
    site: string;
    sql: string;
    drastic: boolean;
    trigger: ReactNode;
    onConfirm: (confirm: string) => void;
}) {
    const [typed, setTyped] = useState('');

    return (
        <AlertDialog onOpenChange={() => setTyped('')}>
            <AlertDialogTrigger asChild>{trigger}</AlertDialogTrigger>
            <AlertDialogContent className="sm:max-w-2xl">
                <AlertDialogHeader>
                    <AlertDialogTitle>Change data in {site}’s live database?</AlertDialogTitle>
                    <AlertDialogDescription>
                        {drastic
                            ? 'This drops or empties something (DROP, TRUNCATE, or a DELETE or UPDATE with no WHERE). The Console backs the database up first, so you can restore it from Backups. '
                            : 'The Site sees the change at once. The database is backed up every night at 03:00 UTC, so a restore goes back to the last backup. '}
                        It runs in one transaction, which stops after 30 seconds.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <pre className="max-h-48 overflow-auto rounded-lg bg-zinc-50 p-3 font-mono text-xs whitespace-pre-wrap dark:bg-white/5">
                    {sql}
                </pre>
                {drastic && (
                    <div className="space-y-1">
                        <Text className="text-sm">
                            Type <span className="font-mono font-medium">{site}</span> to run it.
                        </Text>
                        <Input value={typed} onChange={(event) => setTyped(event.target.value)} autoComplete="off" />
                    </div>
                )}
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <AlertDialogAction
                        variant="destructive"
                        disabled={drastic && typed.trim() !== site}
                        onClick={() => onConfirm(typed.trim())}
                    >
                        {drastic ? 'Back up and run' : 'Run and change data'}
                    </AlertDialogAction>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

function SqlEditor({ site, tables, initialSql }: { site: string; tables: Table[] | null; initialSql: string }) {
    const [sql, setSql] = useState(initialSql);
    const [running, setRunning] = useState(false);
    const [result, setResult] = useState<Result | null>(null);
    // The statement the rows shown came from, to run again after one of them is edited.
    const [ran, setRan] = useState<string | null>(null);
    const [notice, setNotice] = useState<string | null>(null);
    const [version, setVersion] = useState(0);
    // The statement Postgres refused to run as a read, which may now run as a change.
    const [refused, setRefused] = useState<{ sql: string; drastic: boolean } | null>(null);

    useEffect(() => setSql(initialSql), [initialSql]);

    const run = async (change = false, confirm?: string) => {
        setRunning(true);
        const statement = change && refused ? refused.sql : sql;
        const answer = await runQuery(site, { sql: statement, change, confirm });
        setRunning(false);
        setResult(answer);
        setRan(statement);
        setNotice(null);
        setVersion((count) => count + 1);
        setRefused(
            !change && answer.kind === 'failed' && answer.changes_data
                ? { sql: statement, drastic: answer.drastic }
                : null,
        );
    };

    const changed = async (message: string) => {
        setNotice(message);
        if (ran === null) {
            return;
        }
        const answer = await runQuery(site, { sql: ran });
        setResult(answer);
        setVersion((count) => count + 1);
    };

    return (
        <div className="space-y-3">
            <Textarea
                value={sql}
                onChange={(event) => setSql(event.target.value)}
                onKeyDown={(event) => {
                    if (event.key === 'Enter' && (event.metaKey || event.ctrlKey) && !running) {
                        event.preventDefault();
                        void run();
                    }
                }}
                rows={8}
                spellCheck={false}
                placeholder="SELECT * FROM users ORDER BY id DESC LIMIT 20"
                className="font-mono text-sm"
            />
            <div className="flex flex-wrap items-center gap-3">
                <Button disabled={running || sql.trim() === ''} onClick={() => void run()}>
                    {running ? 'Running…' : 'Run'}
                </Button>
                <Text className="text-xs">
                    One statement at a time, as {site}’s own database role. It only reads unless you say it may change
                    data. Ctrl or ⌘ + Enter runs it.
                </Text>
            </div>
            {refused && refused.sql === sql && (
                <Callout variant="warning" heading="This statement changes data">
                    <p className="mb-2">Nothing was changed. Run it again only if you mean to change the live data.</p>
                    <ChangeDialog
                        site={site}
                        sql={refused.sql}
                        drastic={refused.drastic}
                        trigger={
                            <Button variant="destructive" size="sm" disabled={running}>
                                Run and change data…
                            </Button>
                        }
                        onConfirm={(confirm) => void run(true, confirm)}
                    />
                </Callout>
            )}
            {notice && <Text className="text-sm text-emerald-700 dark:text-emerald-300">{notice}</Text>}
            {result && (
                <ResultView
                    key={version}
                    result={result}
                    editing={{
                        site,
                        table: editableTable(result, tables),
                        onChanged: (message) => void changed(message),
                    }}
                />
            )}
        </div>
    );
}

type Field = { mode: 'default' | 'null' | 'value'; value: string };

/** The form to add a row. Columns left on Default get their default, such as the next id. */
function AddRowSheet({
    site,
    table,
    onClose,
    onSaved,
}: {
    site: string;
    table: Table;
    onClose: () => void;
    onSaved: (message: string) => void;
}) {
    const columns = table.columns.map((column) => column.name);
    const [fields, setFields] = useState<Record<string, Field>>(() =>
        Object.fromEntries(columns.map((column) => [column, { mode: 'default', value: '' }])),
    );
    const [error, setError] = useState<string | null>(null);
    const [saving, setSaving] = useState(false);

    const given = columns.filter((column) => fields[column].mode !== 'default');
    const value = (column: string): Value => (fields[column].mode === 'null' ? null : fields[column].value);
    const statement =
        given.length === 0
            ? `INSERT INTO ${identifier(table.name)} DEFAULT VALUES`
            : `INSERT INTO ${identifier(table.name)} (${given.map(identifier).join(', ')}) VALUES (${given
                  .map((column) => literal(value(column)))
                  .join(', ')})`;

    const save = async () => {
        setSaving(true);
        const answer = await runQuery(site, { sql: statement, change: true });
        setSaving(false);
        if (answer.kind === 'failed') {
            setError(answer.message);
            return;
        }
        onSaved('Added the row.');
    };

    const set = (column: string, field: Partial<Field>) =>
        setFields((current) => ({ ...current, [column]: { ...current[column], ...field } }));

    return (
        <Sheet open onOpenChange={(next) => !next && onClose()}>
            <SheetContent className="w-full overflow-y-auto sm:max-w-xl">
                <SheetHeader>
                    <SheetTitle>
                        Add a row to <span className="font-mono">{table.name}</span>
                    </SheetTitle>
                    <SheetDescription>
                        Columns you leave on Default get their default, such as the next id. Values are typed as
                        Postgres shows them, such as 2026-12-21 10:00:00+00 or {'{"a": 1}'}.
                    </SheetDescription>
                </SheetHeader>
                <div className="space-y-4 px-4">
                    {table.columns.map((column) => {
                        const field = fields[column.name];

                        return (
                            <div key={column.name} className="space-y-1">
                                <div className="flex items-center gap-2 text-sm">
                                    <span className="font-mono font-medium">{column.name}</span>
                                    <span className="font-mono text-xs text-zinc-400">{column.type}</span>
                                    {field.mode !== 'default' && (
                                        <button
                                            type="button"
                                            className="ms-auto text-xs text-zinc-500 hover:underline"
                                            onClick={() => set(column.name, { mode: 'default', value: '' })}
                                        >
                                            Use the default
                                        </button>
                                    )}
                                </div>
                                <Textarea
                                    rows={1}
                                    value={field.mode === 'null' ? '' : field.value}
                                    placeholder={
                                        field.mode === 'null'
                                            ? 'NULL'
                                            : field.mode === 'default'
                                              ? 'Default'
                                              : undefined
                                    }
                                    disabled={field.mode === 'null'}
                                    onChange={(event) => set(column.name, { mode: 'value', value: event.target.value })}
                                    className="min-h-9 font-mono text-xs"
                                />
                                {column.nullable && (
                                    <label className="flex items-center gap-2 text-xs text-zinc-500">
                                        <Checkbox
                                            checked={field.mode === 'null'}
                                            onCheckedChange={(checked) =>
                                                set(column.name, checked ? { mode: 'null' } : { mode: 'value' })
                                            }
                                        />
                                        NULL
                                    </label>
                                )}
                            </div>
                        );
                    })}
                    <div className="space-y-1">
                        <Text className="text-xs">This runs:</Text>
                        <pre className="overflow-x-auto rounded-lg bg-zinc-50 p-3 font-mono text-xs whitespace-pre-wrap dark:bg-white/5">
                            {statement}
                        </pre>
                    </div>
                    {error && <p className="text-sm whitespace-pre-wrap text-destructive">{error}</p>}
                </div>
                <SheetFooter>
                    <Button disabled={saving} onClick={() => void save()}>
                        {saving ? 'Adding…' : 'Add the row'}
                    </Button>
                    <Text className="text-xs">It changes the live database at once.</Text>
                </SheetFooter>
            </SheetContent>
        </Sheet>
    );
}

/** The row's primary key, as a WHERE clause. */
function whereRow(table: Table, columns: string[], row: Value[]): string {
    return table.columns
        .filter((column) => column.primary)
        .map((column) => `${identifier(column.name)} = ${literal(row[columns.indexOf(column.name)])}`)
        .join(' AND ');
}

function DeleteRowButton({
    site,
    statement,
    onDeleted,
}: {
    site: string;
    statement: string;
    onDeleted: (message: string) => void;
}) {
    const [error, setError] = useState<string | null>(null);
    const [open, setOpen] = useState(false);
    const [deleting, setDeleting] = useState(false);

    return (
        <AlertDialog
            open={open}
            onOpenChange={(next) => {
                setOpen(next);
                setError(null);
            }}
        >
            <AlertDialogTrigger asChild>
                <Button
                    variant="ghost"
                    size="sm"
                    aria-label="Delete this row"
                    title="Delete this row"
                    className="size-7 p-0 text-zinc-400 hover:text-red-600 dark:hover:text-red-400"
                >
                    <X className="size-4" />
                </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
                <AlertDialogHeader>
                    <AlertDialogTitle>Delete this row from {site}’s live database?</AlertDialogTitle>
                    <AlertDialogDescription>
                        It is gone at once. The database is backed up every night at 03:00 UTC, so a restore goes back
                        to the last backup.
                    </AlertDialogDescription>
                </AlertDialogHeader>
                <pre className="overflow-x-auto rounded-lg bg-zinc-50 p-3 font-mono text-xs whitespace-pre-wrap dark:bg-white/5">
                    {statement}
                </pre>
                {error && <p className="text-sm whitespace-pre-wrap text-destructive">{error}</p>}
                <AlertDialogFooter>
                    <AlertDialogCancel>Cancel</AlertDialogCancel>
                    <Button
                        variant="destructive"
                        disabled={deleting}
                        onClick={async () => {
                            setDeleting(true);
                            const answer = await runQuery(site, { sql: statement, change: true });
                            setDeleting(false);
                            if (answer.kind === 'failed') {
                                setError(answer.message);
                            } else if (answer.kind === 'done' && /^DELETE 0$/m.test(answer.message)) {
                                setError('No row matched. It may have been deleted already. Reload the rows.');
                            } else {
                                setOpen(false);
                                onDeleted('Deleted the row.');
                            }
                        }}
                    >
                        {deleting ? 'Deleting…' : 'Delete the row'}
                    </Button>
                </AlertDialogFooter>
            </AlertDialogContent>
        </AlertDialog>
    );
}

type CellEdit = { row: number; column: number; value: Value };

/**
 * A page of rows whose cells edit in place when the table has a primary key: a click opens the
 * cell, Enter saves it to the live database and Esc puts it back. Each row's x, just outside the
 * table, deletes it after asking.
 */
function EditableRows({
    site,
    table,
    columns,
    rows,
    editable,
    sort,
    onSort,
    onChanged,
}: {
    site: string;
    table: Table;
    columns: string[];
    rows: Value[][];
    editable: boolean;
    sort?: Sort;
    /** Lets a click on a column's header change the sort. */
    onSort?: (column: string) => void;
    onChanged: (message: string) => void;
}) {
    const [editing, setEditing] = useState<CellEdit | null>(null);
    const [saving, setSaving] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const last = columns.length - 1;

    const open = (row: number, column: number) => {
        if (!editable || saving || (editing?.row === row && editing.column === column)) {
            return;
        }
        setEditing({ row, column, value: rows[row][column] });
        setError(null);
    };
    const cancel = () => {
        setEditing(null);
        setError(null);
    };
    const save = async (edit: CellEdit) => {
        const row = rows[edit.row];
        if (edit.value === row[edit.column]) {
            cancel();
            return;
        }
        const column = columns[edit.column];
        setSaving(true);
        const answer = await runQuery(site, {
            sql: `UPDATE ${identifier(table.name)} SET ${identifier(column)} = ${literal(edit.value)} WHERE ${whereRow(table, columns, row)}`,
            change: true,
        });
        setSaving(false);
        if (answer.kind === 'failed') {
            setError(answer.message);
            return;
        }
        if (answer.kind === 'done' && /^UPDATE 0$/m.test(answer.message)) {
            setError('No row matched. It may have been changed or deleted since the page loaded. Reload the rows.');
            return;
        }
        cancel();
        onChanged(`Saved ${column}.`);
    };
    const sortable = (column: string) => {
        const type = table.columns.find((candidate) => candidate.name === column)?.type;
        return type !== undefined && !UNSORTABLE_TYPE.test(type);
    };
    const nullable = (column: number) =>
        table.columns.find((candidate) => candidate.name === columns[column])?.nullable !== false;
    const cellBorders = (row: number, column: number) =>
        cn(
            'border-b border-zinc-200 dark:border-zinc-700',
            column === 0 && 'border-l',
            column === last && 'border-r',
            row === rows.length - 1 && column === 0 && 'rounded-bl-xl',
            row === rows.length - 1 && column === last && 'rounded-br-xl',
        );

    return (
        <div className="space-y-2">
            {(onSort || editable) && (
                <Text className="text-xs">
                    {[
                        onSort && 'Click a column name to sort by it.',
                        editable &&
                            'Click a cell to edit it. Enter saves it to the live database, Shift + Enter adds a line, Esc cancels.',
                    ]
                        .filter(Boolean)
                        .join(' ')}
                </Text>
            )}
            <div className="max-h-[65vh] overflow-auto">
                <table className="w-full border-separate border-spacing-0 text-sm">
                    <thead className="sticky top-0 z-10 text-zinc-500 dark:text-zinc-400">
                        <tr>
                            {columns.map((column, index) => {
                                const direction = sort?.column === column ? sort.direction : null;
                                const SortIcon =
                                    direction === 'asc' ? ArrowUp : direction === 'desc' ? ArrowDown : ArrowUpDown;
                                return (
                                    <th
                                        key={index}
                                        aria-sort={
                                            direction === 'asc'
                                                ? 'ascending'
                                                : direction === 'desc'
                                                  ? 'descending'
                                                  : undefined
                                        }
                                        className={cn(
                                            'border-y border-zinc-200 bg-zinc-50 px-3 py-2 text-start font-mono font-medium whitespace-nowrap dark:border-zinc-700 dark:bg-zinc-900',
                                            index === 0 && 'rounded-tl-xl border-l',
                                            index === last && 'rounded-tr-xl border-r',
                                        )}
                                    >
                                        {onSort && sortable(column) ? (
                                            <button
                                                type="button"
                                                onClick={() => onSort(column)}
                                                title={
                                                    direction === 'asc'
                                                        ? 'Sorted ascending. Click to sort descending.'
                                                        : direction === 'desc'
                                                          ? 'Sorted descending. Click for the default order.'
                                                          : 'Click to sort ascending.'
                                                }
                                                className={cn(
                                                    'inline-flex items-center gap-1 hover:text-zinc-800 dark:hover:text-white',
                                                    direction && 'text-zinc-800 dark:text-white',
                                                )}
                                            >
                                                {column}
                                                <SortIcon
                                                    aria-hidden
                                                    className={cn('size-3.5', !direction && 'opacity-40')}
                                                />
                                            </button>
                                        ) : onSort ? (
                                            <span title="This column's type can't be sorted.">{column}</span>
                                        ) : (
                                            column
                                        )}
                                    </th>
                                );
                            })}
                            {editable && <th className="sticky right-0 w-9 bg-background" />}
                        </tr>
                    </thead>
                    <tbody>
                        {rows.map((row, rowIndex) => (
                            <tr key={rowIndex}>
                                {row.map((value, index) =>
                                    editing?.row === rowIndex && editing.column === index ? (
                                        <td key={index} className={cn(cellBorders(rowIndex, index), 'p-1 align-top')}>
                                            <Textarea
                                                autoFocus
                                                rows={1}
                                                value={editing.value ?? ''}
                                                placeholder={editing.value === null ? 'NULL' : undefined}
                                                disabled={saving}
                                                onChange={(event) =>
                                                    setEditing({ ...editing, value: event.target.value })
                                                }
                                                onKeyDown={(event) => {
                                                    if (event.key === 'Enter' && !event.shiftKey) {
                                                        event.preventDefault();
                                                        void save(editing);
                                                    } else if (event.key === 'Escape') {
                                                        event.preventDefault();
                                                        cancel();
                                                    }
                                                }}
                                                className="min-h-8 min-w-48 font-mono text-xs"
                                            />
                                            <div className="mt-1 flex items-center gap-1">
                                                <Button
                                                    size="sm"
                                                    className="h-6 px-2 text-xs"
                                                    disabled={saving}
                                                    onClick={() => void save(editing)}
                                                >
                                                    {saving ? 'Saving…' : 'Save'}
                                                </Button>
                                                {nullable(index) && (
                                                    <Button
                                                        variant="outline"
                                                        size="sm"
                                                        className="h-6 px-2 text-xs"
                                                        disabled={saving}
                                                        onClick={() => void save({ ...editing, value: null })}
                                                    >
                                                        Set NULL
                                                    </Button>
                                                )}
                                                <Button
                                                    variant="ghost"
                                                    size="sm"
                                                    className="h-6 px-2 text-xs"
                                                    disabled={saving}
                                                    onClick={cancel}
                                                >
                                                    Cancel
                                                </Button>
                                            </div>
                                            {error && (
                                                <p className="mt-1 max-w-xs text-xs whitespace-pre-wrap text-destructive">
                                                    {error}
                                                </p>
                                            )}
                                        </td>
                                    ) : (
                                        <td
                                            key={index}
                                            title={editable ? 'Click to edit' : (value ?? 'NULL')}
                                            onClick={() => open(rowIndex, index)}
                                            className={cn(
                                                cellBorders(rowIndex, index),
                                                'max-w-xs truncate px-3 py-1.5 font-mono text-xs',
                                                editable && 'cursor-pointer hover:bg-zinc-50 dark:hover:bg-white/5',
                                            )}
                                        >
                                            {value === null ? <NullValue /> : value}
                                        </td>
                                    ),
                                )}
                                {editable && (
                                    <td className="sticky right-0 bg-background ps-1 align-middle">
                                        <DeleteRowButton
                                            site={site}
                                            statement={`DELETE FROM ${identifier(table.name)} WHERE ${whereRow(table, columns, row)}`}
                                            onDeleted={onChanged}
                                        />
                                    </td>
                                )}
                            </tr>
                        ))}
                    </tbody>
                </table>
            </div>
        </div>
    );
}

/** A page of the table's rows, in primary key order unless a column header sets a sort. */
function Browser({ site, table, onQuery }: { site: string; table: Table; onQuery: (sql: string) => void }) {
    const [page, setPage] = useState(0);
    const [result, setResult] = useState<Result | null>(null);
    const [loading, setLoading] = useState(false);
    const [adding, setAdding] = useState(false);
    const [notice, setNotice] = useState<string | null>(null);
    const [sort, setSort] = useState<Sort>(null);
    const keys = table.columns.filter((column) => column.primary);
    const editable = keys.length > 0;
    const order = [
        ...(sort ? [`${identifier(sort.column)} ${sort.direction === 'asc' ? 'ASC' : 'DESC'}`] : []),
        ...keys.filter((column) => column.name !== sort?.column).map((column) => identifier(column.name)),
    ];
    const sql = `SELECT * FROM ${identifier(table.name)}${
        order.length > 0 ? ` ORDER BY ${order.join(', ')}` : ''
    } LIMIT ${PAGE_SIZE + 1} OFFSET ${page * PAGE_SIZE}`;

    const load = useCallback(async () => {
        setLoading(true);
        setResult(await runQuery(site, { sql }));
        setLoading(false);
    }, [site, sql]);

    useEffect(() => {
        void load();
    }, [load]);

    const changed = (message: string) => {
        setAdding(false);
        setNotice(message);
        void load();
    };
    const rows = result?.kind === 'rows' ? result.rows.slice(0, PAGE_SIZE) : [];
    const columns = result?.kind === 'rows' ? result.columns : [];
    const hasMore = result?.kind === 'rows' && result.rows.length > PAGE_SIZE;

    return (
        <div className="min-w-0 space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                <h3 className="me-auto font-mono text-base font-medium text-zinc-800 dark:text-white">{table.name}</h3>
                <Button variant="outline" size="sm" disabled={loading} onClick={() => void load()}>
                    Reload
                </Button>
                <Button
                    variant="outline"
                    size="sm"
                    onClick={() => onQuery(`SELECT * FROM ${identifier(table.name)} LIMIT 100`)}
                >
                    Query in SQL
                </Button>
                <Button size="sm" onClick={() => setAdding(true)}>
                    Add a row
                </Button>
            </div>
            {!editable && (
                <Text className="text-xs">
                    This table has no primary key, so its rows can’t be edited or deleted here. Use SQL instead.
                </Text>
            )}
            {notice && <Text className="text-sm text-emerald-700 dark:text-emerald-300">{notice}</Text>}
            {result === null || (loading && result.kind !== 'rows') ? (
                <Text>Loading…</Text>
            ) : result.kind !== 'rows' ? (
                <div className="space-y-2">
                    <ResultView result={result} />
                    {sort && (
                        <Button variant="outline" size="sm" onClick={() => setSort(null)}>
                            Use the default order
                        </Button>
                    )}
                </div>
            ) : rows.length === 0 ? (
                <Text>{page === 0 ? 'No rows yet.' : 'No more rows.'}</Text>
            ) : (
                <EditableRows
                    key={`${page}:${sort?.column ?? ''}:${sort?.direction ?? ''}`}
                    site={site}
                    table={table}
                    columns={columns}
                    rows={rows}
                    editable={editable}
                    sort={sort}
                    onSort={(column) => {
                        setSort(nextSort(sort, column));
                        setPage(0);
                    }}
                    onChanged={changed}
                />
            )}
            <div className="flex items-center gap-2">
                <Button variant="outline" size="sm" disabled={page === 0 || loading} onClick={() => setPage(page - 1)}>
                    Previous
                </Button>
                <Button variant="outline" size="sm" disabled={!hasMore || loading} onClick={() => setPage(page + 1)}>
                    Next
                </Button>
                {rows.length > 0 && (
                    <Text className="text-xs">
                        Rows {page * PAGE_SIZE + 1}–{page * PAGE_SIZE + rows.length}
                    </Text>
                )}
            </div>
            {adding && <AddRowSheet site={site} table={table} onClose={() => setAdding(false)} onSaved={changed} />}
        </div>
    );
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
                                'w-full truncate rounded-lg px-3 py-1.5 text-start font-mono text-sm',
                                table.name === selected
                                    ? 'bg-zinc-100 font-medium text-zinc-900 dark:bg-zinc-700 dark:text-white'
                                    : 'text-zinc-600 hover:bg-zinc-50 dark:text-zinc-300 dark:hover:bg-zinc-700/50',
                            )}
                        >
                            {table.name}
                        </button>
                    </li>
                ))}
                {matching.length === 0 && <li className="px-3 py-1.5 text-sm text-zinc-500">No tables match.</li>}
            </ul>
        </div>
    );
}

export default function Data({ site, tables }: Props) {
    const fromUrl = typeof window === 'undefined' ? null : new URLSearchParams(window.location.search).get('table');
    const [view, setView] = useState<'rows' | 'sql'>('rows');
    const [selected, setSelected] = useState<string | null>(
        tables?.find((table) => table.name === fromUrl)?.name ?? tables?.[0]?.name ?? null,
    );
    const [sql, setSql] = useState('');
    const table = tables?.find((candidate) => candidate.name === selected);

    return (
        <AppLayout
            title="Data"
            description={
                <>
                    <span className="mb-1 flex gap-2">
                        <TextLink href={`/sites/${site.name}`}>{site.name}</TextLink>
                        <span className="text-zinc-400">/</span>
                        <TextLink href={`/sites/${site.name}/database`}>Database</TextLink>
                        <span className="text-zinc-400">/</span>
                        <TextLink href={`/sites/${site.name}/backups`}>Backups</TextLink>
                    </span>
                    The rows in {site.name}’s live database, and SQL to run on it. Changes reach the Site at once; the
                    database is backed up every night at 03:00 UTC.
                </>
            }
        >
            <div className="space-y-3">
                <div className="inline-flex rounded-lg border border-zinc-200 p-0.5 dark:border-zinc-700">
                    {(['rows', 'sql'] as const).map((option) => (
                        <button
                            key={option}
                            type="button"
                            aria-pressed={view === option}
                            onClick={() => setView(option)}
                            className={cn(
                                'rounded-md px-3 py-1 text-sm',
                                view === option
                                    ? 'bg-zinc-100 font-medium text-zinc-900 dark:bg-zinc-700 dark:text-white'
                                    : 'text-zinc-500 hover:text-zinc-800 dark:text-zinc-400 dark:hover:text-white',
                            )}
                        >
                            {option === 'rows' ? 'Rows' : 'SQL'}
                        </button>
                    ))}
                </div>
                <div className={cn(view !== 'rows' && 'hidden')}>
                    <SectionHeader title="Rows" />
                    {tables === null ? (
                        <Text>Couldn't read the tables from the Shared Server.</Text>
                    ) : tables.length === 0 ? (
                        <Text>The database has no tables yet. They appear after a Deployment runs its migrations.</Text>
                    ) : (
                        <div className="mt-3 grid grid-cols-[minmax(9rem,14rem)_minmax(0,1fr)] content-start gap-4">
                            <TableList tables={tables} selected={selected} onSelect={setSelected} />
                            {table && view === 'rows' && (
                                <Browser
                                    key={table.name}
                                    site={site.name}
                                    table={table}
                                    onQuery={(query) => {
                                        setSql(query);
                                        setView('sql');
                                    }}
                                />
                            )}
                        </div>
                    )}
                </div>
                <div className={cn(view !== 'sql' && 'hidden')}>
                    <SectionHeader title="SQL" />
                    <div className="mt-3">
                        <SqlEditor site={site.name} tables={tables} initialSql={sql} />
                    </div>
                </div>
            </div>
        </AppLayout>
    );
}
