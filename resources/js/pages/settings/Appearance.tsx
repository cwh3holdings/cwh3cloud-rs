import { Monitor, Moon, Sun } from 'lucide-react';
import { useState } from 'react';

import { SettingsLayout } from '@/components/settings-layout';
import { cn } from '@/lib/utils';

type Appearance = 'light' | 'dark' | 'system';

const OPTIONS: { value: Appearance; label: string; icon: typeof Sun }[] = [
    { value: 'light', label: 'Light', icon: Sun },
    { value: 'dark', label: 'Dark', icon: Moon },
    { value: 'system', label: 'System', icon: Monitor },
];

function apply(appearance: Appearance) {
    localStorage.setItem('appearance', appearance);
    const dark =
        appearance === 'dark' || (appearance === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.classList.toggle('dark', dark);
}

export default function AppearancePage() {
    const [appearance, setAppearance] = useState<Appearance>(
        () => (localStorage.getItem('appearance') as Appearance | null) ?? 'system',
    );

    return (
        <SettingsLayout heading="Appearance" subheading="Update the appearance settings for your account">
            <div
                role="radiogroup"
                aria-label="Appearance"
                className="inline-flex w-full rounded-lg bg-zinc-800/5 p-1 dark:bg-white/10"
            >
                {OPTIONS.map(({ value, label, icon: Icon }) => (
                    <button
                        key={value}
                        type="button"
                        role="radio"
                        aria-checked={appearance === value}
                        onClick={() => {
                            apply(value);
                            setAppearance(value);
                        }}
                        className={cn(
                            'flex h-8 flex-1 cursor-pointer items-center justify-center gap-2 rounded-md text-sm font-medium',
                            appearance === value
                                ? 'bg-white text-zinc-800 shadow-xs dark:bg-white/20 dark:text-white'
                                : 'text-zinc-600 hover:text-zinc-800 dark:text-white/70 dark:hover:text-white',
                        )}
                    >
                        <Icon className="size-4" />
                        {label}
                    </button>
                ))}
            </div>
        </SettingsLayout>
    );
}
