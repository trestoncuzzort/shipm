extern volatile unsigned pin;

void pulse(void)
{
  pin = 0;
}
