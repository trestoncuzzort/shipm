typedef unsigned int whole;
typedef whole number;
enum state { IDLE, BUSY, DONE };
struct unused { long a; int b; };

number next(number at, enum state now)
{
  return now != BUSY ? at : at + 1;
}
