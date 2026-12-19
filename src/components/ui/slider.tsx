import * as React from "react";
import * as SliderPrimitive from "@radix-ui/react-slider";
import { cn } from "@/lib/utils";

export const Slider = React.forwardRef<
  React.ElementRef<typeof SliderPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof SliderPrimitive.Root> & {
    rangeClassName?: string;
    thumbClassName?: string;
  }
>(({ className, orientation = "horizontal", rangeClassName, thumbClassName, ...props }, ref) => (
  <SliderPrimitive.Root
    ref={ref}
    orientation={orientation}
    className={cn(
      "relative flex touch-none select-none items-center group",
      orientation === "vertical"
        ? "h-full w-5 flex-col justify-center"
        : "w-full h-4",
      props.disabled && "opacity-40 cursor-not-allowed",
      className,
    )}
    {...props}
  >
    <SliderPrimitive.Track
      className={cn(
        "relative grow overflow-hidden rounded-full bg-white/[0.1]",
        orientation === "vertical" ? "w-[3px] h-full" : "h-[3px] w-full",
      )}
    >
      <SliderPrimitive.Range
        className={cn(
          "absolute bg-[#818CF8]",
          orientation === "vertical" ? "w-full" : "h-full",
          rangeClassName,
        )}
      />
    </SliderPrimitive.Track>
    <SliderPrimitive.Thumb
      className={cn(
        "block h-2.5 w-2.5 rounded-full bg-[#F3F4F6] shadow-sm ring-0 transition-transform duration-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#818CF8] group-hover:scale-110",
        thumbClassName,
      )}
    />
  </SliderPrimitive.Root>
));
Slider.displayName = SliderPrimitive.Root.displayName;
