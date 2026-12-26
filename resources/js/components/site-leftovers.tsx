import { TextLink } from '@/components/typography';

/** Something a removed Site leaves outside the Shared Server (src/support/site_removal.rs). */
export type Leftover = { key: string; label: string; names: string[]; url: string | null };

/** `note` says why it stays. */
type Listed = Leftover & { note?: string | null };

export function LeftoverList({ leftovers }: { leftovers: Listed[] }) {
    return (
        <ul className="divide-y divide-zinc-200 text-sm dark:divide-zinc-700">
            {leftovers.map((leftover) => (
                <li
                    key={`${leftover.label} ${leftover.names.join(' ')}`}
                    className="flex flex-wrap items-baseline gap-x-3 gap-y-1 py-2"
                >
                    <span className="font-medium text-zinc-800 dark:text-white">{leftover.label}</span>
                    <span className="font-mono text-xs break-all text-zinc-500 dark:text-zinc-400">
                        {leftover.names.join(', ')}
                    </span>
                    {leftover.url && (
                        <TextLink href={leftover.url} target="_blank" rel="noreferrer" className="ms-auto">
                            Open
                        </TextLink>
                    )}
                    {leftover.note && <p className="w-full text-zinc-500 dark:text-zinc-400">{leftover.note}</p>}
                </li>
            ))}
        </ul>
    );
}
