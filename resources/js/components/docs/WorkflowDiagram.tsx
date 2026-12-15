import type { Lang } from './ArchitectureDiagram';

export function WorkflowDiagram({ lang }: { lang: Lang }) {
    const labels =
        lang === 'fa'
            ? {
                  s1: '۱. سازمان و پروژه',
                  s1sub: 'Organization → Project',
                  s2: '۲. نصب روی کامپیوتر',
                  s2sub: '/commander/install',
                  s3: '۳. افزودن پوشه',
                  s3sub: '+ Add folder (Workspace)',
                  s4: '۴. تایید محلی',
                  s4sub: 'roxicommander allow',
                  s5: '۵. اتصال MCP به AI',
                  s5sub: 'ChatGPT · Gemini · Claude',
              }
            : {
                  s1: '1. Org & Project',
                  s1sub: 'Create in web panel',
                  s2: '2. Install Agent',
                  s2sub: '/commander/install',
                  s3: '3. Add Folder',
                  s3sub: '+ Add folder (Workspace)',
                  s4: '4. Local Approval',
                  s4sub: 'roxicommander allow',
                  s5: '5. Connect AI',
                  s5sub: 'ChatGPT · Gemini · Claude',
              };

    return (
        <div dir="ltr" className="rounded-xl border bg-muted/20 p-4 overflow-x-auto">
            <div className="min-w-[680px]">
                <svg viewBox="0 0 880 110" className="w-full h-auto select-none" role="img" aria-label="A to Z Setup Flow">
                    <defs>
                        <marker
                            id="flow-arrow"
                            viewBox="0 0 10 10"
                            refX="8"
                            refY="5"
                            markerWidth="6"
                            markerHeight="6"
                            orient="auto"
                        >
                            <path d="M 0 1 L 10 5 L 0 9 z" className="fill-muted-foreground" />
                        </marker>
                    </defs>

                    {[
                        { x: 10, title: labels.s1, sub: labels.s1sub, accent: false },
                        { x: 186, title: labels.s2, sub: labels.s2sub, accent: false },
                        { x: 362, title: labels.s3, sub: labels.s3sub, accent: false },
                        { x: 538, title: labels.s4, sub: labels.s4sub, accent: false },
                        { x: 714, title: labels.s5, sub: labels.s5sub, accent: true },
                    ].map((node, i) => (
                        <g key={node.x}>
                            <rect
                                x={node.x}
                                y={16}
                                width={154}
                                height={76}
                                rx={12}
                                className={
                                    node.accent
                                        ? 'fill-primary/10 stroke-primary stroke-[1.6]'
                                        : 'fill-background stroke-border stroke-[1.2]'
                                }
                            />
                            <text
                                x={node.x + 77}
                                y={46}
                                textAnchor="middle"
                                className={
                                    node.accent
                                        ? 'fill-primary text-[12px] font-semibold'
                                        : 'fill-foreground text-[12px] font-semibold'
                                }
                                style={{ fontFamily: lang === 'fa' ? 'Vazirmatn, sans-serif' : undefined }}
                            >
                                {node.title}
                            </text>
                            <text
                                x={node.x + 77}
                                y={69}
                                textAnchor="middle"
                                className="fill-muted-foreground text-[10px] font-mono"
                            >
                                {node.sub}
                            </text>
                            {i < 4 && (
                                <line
                                    x1={node.x + 156}
                                    y1={54}
                                    x2={node.x + 174}
                                    y2={54}
                                    className="stroke-muted-foreground"
                                    strokeWidth="1.6"
                                    markerEnd="url(#flow-arrow)"
                                />
                            )}
                        </g>
                    ))}
                </svg>
            </div>
        </div>
    );
}
