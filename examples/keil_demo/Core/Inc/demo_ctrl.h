#ifndef DEMO_CTRL_H
#define DEMO_CTRL_H

#include <stdint.h>

#define DEMO_CTRL_RATE_HZ 1000U

typedef struct {
    float kp_shadow;
    float kp_used;
    float ki_shadow;
    float output;
    uint32_t tick;
} DemoControllerState;

void DemoCtrl_Init(DemoControllerState *state);
void DemoCtrl_Step(DemoControllerState *state, float feedback, float setpoint);

#endif /* DEMO_CTRL_H */
