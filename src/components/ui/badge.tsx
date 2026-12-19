import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils";

const badgeVariants = cva(
  "inline-flex items-center gap-1 rounded-md border px-1.5 py-0.5 text-[10px] font-medium tracking-[0.04em] uppercase tabular-mono select-none",
  {
    variants: {
      variant: {
        default: "border-white/[0.08] bg-white/[0.04] text-[#8A8F98]",
        hires: "border-[#818CF8]/30 bg-[#818CF8]/10 text-[#C7D2FE]",
        bitperfect: "border-[#34D399]/30 bg-[#34D399]/10 text-[#34D399]",
        enhanced: "border-[#60A5FA]/30 bg-[#60A5FA]/10 text-[#60A5FA]",
        shared: "border-[#FBBF24]/30 bg-[#FBBF24]/10 text-[#FBBF24]",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export function Badge({ className, variant, ...props }: BadgeProps) {
  return (
    <span className={cn(badgeVariants({ variant }), className)} {...props} />
  );
}
