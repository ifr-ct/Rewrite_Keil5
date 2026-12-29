#ifndef CONTROL_H
#define CONTROL_H

#include <stdint.h>

typedef struct {
    float kp_shadow;
    float kp_used;
    float ki_shadow;
    float setpoint;
    float output;
    uint32_t tick;
} ControlState;

void control_init(ControlState *s);
void control_step(ControlState *s, float feedback);

#endif /* CONTROL_H */
