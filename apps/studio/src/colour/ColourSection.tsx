// The Colour sections in today's Properties panel: what comes before the five rows and what comes after them. In the new
// screen each of them is an inspector section of its own (tab `colour`), and this file goes.
import { ColourCurves } from './Curves'
import { GradeBar } from './GradeBar'
import { ColourLut } from './LutSection'
import { Scopes } from './Scopes'
import { ColourWheels } from './Wheels'

export const ColourTop = () => (
  <>
    <Scopes />
    <GradeBar />
  </>
)
export const ColourMore = () => (
  <>
    <ColourWheels />
    <ColourCurves />
    <ColourLut />
  </>
)
