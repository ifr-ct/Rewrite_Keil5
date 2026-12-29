#include "control.h"

void control_init(ControlState *s)
{
    s->kp_shadow = 0.20f;
    s->kp_used = 0.20f;
    s->ki_shadow = 0.05f;
    s->setpoint = 1.0f;
    s->output = 0.0f;
    s->tick = 0U;
}

void control_step(ControlState *s, float feedback)
{
    float err = s->setpoint - feedback;
    s->kp_used = s->kp_shadow;
    s->output = s->kp_used * err;
    s->tick++;
}
