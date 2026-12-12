import type { ComponentProps } from 'react';

export function AppLogoIcon(props: ComponentProps<'svg'>) {
    return (
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="5 7 23 17" {...props}>
            <g fill="currentColor">
                <circle cx="10" cy="19.5" r="4.5" />
                <circle cx="16.5" cy="13.5" r="6.5" />
                <circle cx="22.5" cy="18.5" r="5.5" />
                <rect x="10" y="18" width="12.5" height="6" />
            </g>
        </svg>
    );
}
