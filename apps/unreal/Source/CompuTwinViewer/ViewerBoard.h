#pragma once

#include "CoreMinimal.h"

class AActor;

namespace CT
{
struct FPage;
FBox DrawInterior(AActor* Stage, const FPage& Page);
}
