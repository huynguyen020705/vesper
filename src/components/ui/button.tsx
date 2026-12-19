import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "@/lib/utils";

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-lg text-[13px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[#818CF8] disabled:pointer-events-none disabled:opacity-40 select-none",
  {
    variants: {
      variant: {
        default: "bg-[#818CF8] text-[#0A0B0D] hover:bg-[#93A0FB]",
        secondary:
          "bg-[#161920] text-[#F3F4F6] border border-white/[0.08] hover:bg-[#1E222B]",
        ghost:
          "text-[#8A8F98] hover:text-[#F3F4F6] hover:bg-white/[0.06]",
        outline:
          "border border-white/[0.1] bg-transparent text-[#F3F4F6] hover:bg-white/[0.05]",
        danger:
          "bg-[#F87171]/15 text-[#F87171] border border-[#F87171]/25 hover:bg-[#F87171]/25",
      },
      size: {
        sm: "h-7 px-2.5 text-xs",
        default: "h-8 px-3",
        lg: "h-9 px-4 text-sm",
        icon: "h-8 w-8",
        "icon-sm": "h-7 w-7",
      },
    },
    defaultVariants: {
      variant: "ghost",
      size: "default",
    },
  },
);

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, ...props }, ref) => (
    <button
      ref={ref}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  ),
);
Button.displayName = "Button";
